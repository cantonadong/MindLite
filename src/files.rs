//! Native file and clipboard services. Initialize COM as STA on the dialog thread.
use std::{
    ffi::OsString, fs::{self, OpenOptions}, io::{Read, Write, ErrorKind},
    os::windows::ffi::OsStringExt, path::{Path, PathBuf},
    sync::{OnceLock, atomic::{AtomicU64, Ordering}}, time::SystemTime,
};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, ERROR_CANCELLED},
        Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH},
        System::{Com::*, DataExchange::*, Memory::*},
        UI::{Shell::{*, Common::COMDLG_FILTERSPEC}, WindowsAndMessaging::*},
    },
};

type Result<T> = std::result::Result<T, String>;
const MAX_DOCUMENT: u64 = 20 * 1024 * 1024;
static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

pub struct Files {
    current: Option<PathBuf>,
    startup: Option<PathBuf>,
    dir: PathBuf,
}

/// A candidate document. Confirm recovery or a lossy copy before binding it.
pub struct Document {
    pub content: String,
    pub path: Option<PathBuf>,
    pub recovery: bool,
}

impl Document {
    /// Recovery snapshots are JSON even when the destination ends in .mm.
    pub fn parse(&self) -> Result<crate::formats::Opened> {
        let ext = self.path.as_ref().and_then(|p| p.extension()).and_then(|e| e.to_str()).unwrap_or("mm");
        crate::formats::parse(&self.content, if self.recovery { "mindlite" } else { ext })
    }
}

#[derive(Clone, Copy)]
pub enum Export { Mm, Svg, Png }
impl Export {
    fn extension(self, len: usize) -> Result<&'static str> {
        // The bridge used to count base64 characters for PNG.
        let (ext, mb) = match self { Self::Mm => ("mm",128), Self::Svg => ("svg",128), Self::Png => ("png",96) };
        if len > mb << 20 { return Err("导出内容过大，请缩小图片后重试。".into()); }
        Ok(ext)
    }
}

impl Files {
    /// Use local app data and the first command-line argument.
    pub fn new() -> Self {
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        Self::with_base(base, std::env::args_os().nth(1).map(PathBuf::from))
    }

    /// Supply the parent of MindLite and an optional startup file.
    pub fn with_base(base: PathBuf, startup: Option<PathBuf>) -> Self {
        Self { current: None, startup, dir: base.join("MindLite") }
    }

    /// Destination used by ordinary Save.
    pub fn current(&self) -> Option<&Path> { self.current.as_deref() }

    /// Bind an accepted document. Pass None for new documents, imports and copies.
    pub fn set_current(&mut self, path: Option<PathBuf>) { self.current = path; }

    /// Consume the argument first, otherwise offer the last snapshot.
    pub fn startup(&mut self) -> Result<Option<Document>> {
        if let Some(path) = self.startup.take() {
            let path = std::path::absolute(path).map_err(|e| format!("无法确定文件完整路径：{e}"))?;
            return read_document(path).map(Some);
        }
        let Ok(mut content) = read_document_limited(&self.dir.join("recovery.mindlite"), MAX_DOCUMENT * 6 + 65536) else { return Ok(None) };
        let mut path = None;
        if let Ok(mut record) = serde_json::from_str::<serde_json::Value>(&content) {
            if record["recoveryVersion"] == 1 && record["content"].is_string() {
                if let serde_json::Value::String(snapshot) = record["content"].take() { content = snapshot; }
                path = record["path"].as_str().map(PathBuf::from).filter(|p| p.is_absolute());
            }
        }
        Ok(Some(Document { content, path, recovery: true }))
    }

    /// Choose a source. Import restricts the picker to FreeMind.
    pub fn open(&self, owner: HWND, import: bool) -> Result<Option<Document>> {
        let mm = filter(w!("FreeMind 导图"), w!("*.mm"));
        let filters = [filter(w!("思维导图"), w!("*.mm;*.mindlite")), mm, filter(w!("旧版 MindLite 文档"), w!("*.mindlite"))];
        let dialog: IFileOpenDialog = unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }.map_err(win)?;
        let path = pick(owner, &dialog, if import { "导入 FreeMind 导图" } else { "打开思维导图" },
            if import { &filters[1..2] } else { &filters })?;
        drop(dialog);
        path.map(read_document).transpose()
    }

    /// Save serialized FreeMind XML, retaining existing legacy destinations.
    pub fn save(&mut self, owner: HWND, content: &str, save_as: bool, suggested: &str) -> Result<Option<PathBuf>> {
        if content.len() as u64 > MAX_DOCUMENT { return Err("文档超过 20 MB 保存限制。".into()); }
        if !content.trim_start().starts_with("<?xml") || !content.contains("<map ") {
            return Err("FreeMind 文档内容无效，未执行保存。".into());
        }
        log(&format!("save: save_as={save_as}; has_current={}", self.current.is_some()));
        let path = match self.current() {
            Some(p) if !save_as => p.to_owned(),
            _ => {
                let Some(p) = destination(owner, suggested, None, self.current().and_then(Path::parent))? else { return Ok(None) };
                p
            }
        };
        atomic_write(&path, content.as_bytes())?;
        self.current = Some(path.clone());
        Ok(Some(path))
    }

    /// Export raw bytes without changing the active destination.
    pub fn export(&self, owner: HWND, kind: Export, bytes: &[u8], suggested: &str) -> Result<Option<PathBuf>> {
        let ext = kind.extension(bytes.len())?;
        let Some(path) = destination(owner, suggested, Some(ext), None)? else { return Ok(None) };
        self.write_export(&path, bytes)?;
        Ok(Some(path))
    }

    fn write_export(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        if let Some(current) = self.current() {
            let same = current.canonicalize().ok().zip(path.canonicalize().ok()).is_some_and(|(a,b)| a == b);
            if current == path || same {
                return Err("不能将导出文件覆盖到当前 MindLite 文档。".into());
            }
        }
        atomic_write(path, bytes)
    }

    /// Store snapshot and destination together, or clear recovery.
    pub fn checkpoint(&self, content: Option<&str>) -> Result<()> {
        let path = self.dir.join("recovery.mindlite");
        let Some(content) = content else {
            return match fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
                Err(e) => Err(format!("清理恢复记录失败：{e}")),
            };
        };
        if content.len() as u64 > MAX_DOCUMENT { return Err("恢复记录过大。".into()); }
        fs::create_dir_all(&self.dir).map_err(|e| format!("无法创建恢复目录：{e}"))?;
        let mut record = Vec::with_capacity(content.len() + 128);
        record.extend_from_slice(br#"{"content":"#);
        let encode = |e| format!("无法生成恢复记录：{e}");
        serde_json::to_writer(&mut record, content).map_err(encode)?;
        record.extend_from_slice(br#","path":"#);
        serde_json::to_writer(&mut record, &self.current).map_err(encode)?;
        record.extend_from_slice(br#","recoveryVersion":1}"#);
        atomic_write(&path, &record)
    }

    /// Migrate only when the native chart is missing.
    pub fn load_flowchart(&self) -> Result<Option<String>> {
        let path = self.dir.join("flowchart.json");
        match fs::read_to_string(&path) {
            Ok(json) => return Ok(Some(json)),
            Err(e) if e.kind() == ErrorKind::NotFound && !path.is_symlink() => (),
            Err(e) => return Err(format!("无法读取流程图：{e}")),
        }
        let chart = crate::legacy::read_flowchart(&self.dir.join("WebView"))?;
        if let Some(json) = &chart { self.save_flowchart(json)?; }
        Ok(chart)
    }

    /// Replace the stored flowchart atomically.
    pub fn save_flowchart(&self, json: &str) -> Result<()> {
        fs::create_dir_all(&self.dir).map_err(|e| format!("无法创建流程图目录：{e}"))?;
        atomic_write(&self.dir.join("flowchart.json"), json.as_bytes())
    }

    /// Reset the startup log and install the process panic reporter once.
    pub fn init_log(&self) {
        if LOG_PATH.set(start_log(&self.dir)).is_err() { return; }
        install_reporter();
    }
}

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();
fn start_log(base: &Path) -> PathBuf {
    let folder = if fs::create_dir_all(base).is_ok() {
        base.to_owned()
    } else {
        std::env::temp_dir()
    };
    let path = folder.join("mindlite-startup.log");
    let _ = fs::write(&path, b"MindLite startup diagnostics\n");
    append_log(&path, &format!(
        "process={} executable={:?}",
        std::process::id(),
        std::env::current_exe()
    ));
    path
}

fn install_reporter() {
    std::panic::set_hook(Box::new(|info| {
        log(&format!(
            "PANIC: {info}\n{}",
            std::backtrace::Backtrace::force_capture()
        ));
        show_error(&format!("程序启动或运行时发生错误：\n{info}"));
    }));
}

/// Append a timestamped diagnostic.
pub fn log(message: &str) {
    if let Some(path) = LOG_PATH.get() { append_log(path, message); }
}

fn append_log(path: &Path, message: &str) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{:?} {message}", SystemTime::now());
    }
}

/// Display a startup failure with the log location.
pub fn show_error(message: &str) {
    let path = LOG_PATH
        .get()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "未能创建日志文件".into());
    let body = HSTRING::from(format!("{message}\n\n启动日志：{path}"));
    unsafe { MessageBoxW(None, &body, w!("MindLite 启动错误"), MB_OK | MB_ICONERROR); }
}

fn win(e: windows::core::Error) -> String { e.to_string() }
fn filter(pszname: PCWSTR, pszspec: PCWSTR) -> COMDLG_FILTERSPEC { COMDLG_FILTERSPEC { pszName: pszname, pszSpec: pszspec } }

fn pick(owner: HWND, dialog: &IFileDialog, title: &str, filters: &[COMDLG_FILTERSPEC]) -> Result<Option<PathBuf>> {
    unsafe {
        dialog.SetTitle(&HSTRING::from(title)).map_err(win)?;
        dialog.SetFileTypes(filters).map_err(win)?;
        dialog.SetOptions(dialog.GetOptions().map_err(win)? | FOS_FORCEFILESYSTEM).map_err(win)?;
        if let Err(e) = dialog.Show(Some(owner)) {
            if e.code() == ERROR_CANCELLED.to_hresult() { return Ok(None); }
            return Err(win(e));
        }
        let path = dialog.GetResult().map_err(win)?.GetDisplayName(SIGDN_FILESYSPATH).map_err(win)?;
        let result = OsString::from_wide(path.as_wide());
        CoTaskMemFree(Some(path.0.cast()));
        Ok(Some(result.into()))
    }
}

fn destination(owner: HWND, name: &str, export: Option<&str>, folder: Option<&Path>) -> Result<Option<PathBuf>> {
    let ext = export.unwrap_or("mm");
    let title = if export.is_some() { "导出思维导图" } else { "保存 FreeMind 导图" };
    let label = HSTRING::from(if export.is_some() { ext.to_uppercase() } else { "FreeMind 导图".into() });
    let pattern = HSTRING::from(format!("*.{ext}"));
    let path = unsafe {
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).map_err(win)?;
        dialog.SetFileName(&HSTRING::from(suggested(name, ext))).map_err(win)?;
        if let Some(dir) = folder {
            if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(dir), None) {
                dialog.SetFolder(&item).map_err(win)?;
            }
        }
        pick(owner, &dialog, title, &[filter(PCWSTR(label.as_ptr()), PCWSTR(pattern.as_ptr()))])?
    };
    path.map(|p| with_extension(owner, p, ext)).transpose()
}

fn suggested(input: &str, extension: &str) -> String {
    let name: String = input.chars()
        .filter(|c| !c.is_control() && !"\\/:*?\"<>|".contains(*c))
        .take(50)
        .collect();
    let name = name.trim().trim_matches('.');
    let name = if name.is_empty()
        || ["CON", "PRN", "AUX", "NUL", "COM1", "LPT1"].contains(&name.to_uppercase().as_str())
    {
        "思维导图"
    } else {
        name
    };
    format!("{name}.{extension}")
}

fn with_extension(owner: HWND, mut path: PathBuf, extension: &str) -> Result<PathBuf> {
    if path.extension().is_none() {
        path.set_extension(extension);
        if path.exists() {
            let message = HSTRING::from(format!("{} 已存在，是否覆盖？", path.display()));
            if unsafe { MessageBoxW(Some(owner), &message, w!("确认覆盖文件"), MB_YESNO) } != IDYES {
                return Err("已取消覆盖文件。".into());
            }
        }
    } else if !path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case(extension))
    {
        return Err(format!("文件扩展名必须为 .{extension}，请重新选择文件名。"));
    }
    Ok(path)
}

fn read_document(path: PathBuf) -> Result<Document> {
    Ok(Document { content: read_document_limited(&path, MAX_DOCUMENT)?, path: Some(path), recovery: false })
}

fn read_document_limited(path: &Path, limit: u64) -> Result<String> {
    let file = fs::File::open(path).map_err(|e| format!("无法打开文件：{e}"))?;
    let mut content = String::new();
    file.take(limit + 1)
        .read_to_string(&mut content)
        .map_err(|e| format!("无法读取 UTF-8 文档：{e}"))?;
    if content.len() as u64 > limit {
        return Err("文件超过读取大小限制。".into());
    }
    Ok(content)
}

/// Flush a unique sibling before replacing the destination.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    if path.as_os_str().as_encoded_bytes().contains(&0) { return Err("写入失败，原文件保留：文件路径无效。".into()); }
    let parent = path.parent().unwrap_or(Path::new("."));
    let temp = parent.join(format!(".mindlite-{}-{}.tmp", std::process::id(), NEXT_TEMP.fetch_add(1, Ordering::Relaxed)));
    let failed = |e| format!("写入失败，原文件保留：{e}");
    let mut file = OpenOptions::new().write(true).create_new(true).open(&temp).map_err(failed)?;
    let result = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    let result = result.and_then(|_| unsafe {
        MoveFileExW(&HSTRING::from(&*temp), &HSTRING::from(path), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)
            .map_err(std::io::Error::from)
    });
    if result.is_err() { let _ = fs::remove_file(temp); }
    result.map_err(failed)
}

const UNICODE_TEXT: u32 = 13;
const MAX_TEXT: usize = 4 << 20;

struct Clipboard;
impl Clipboard {
    fn open(owner: HWND) -> Result<Self> {
        for _ in 0..5 {
            if unsafe { OpenClipboard(Some(owner)) }.is_ok() { return Ok(Self); }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Err("剪贴板正被其他应用占用，请稍后重试。".into())
    }

    fn get(&self, format: u32) -> Result<Option<String>> {
        let Ok(handle) = (unsafe { GetClipboardData(format) }) else { return Ok(None) };
        read_memory(HGLOBAL(handle.0)).map(Some)
    }
}
impl Drop for Clipboard {
    fn drop(&mut self) { unsafe { let _ = CloseClipboard(); } }
}

fn private_format() -> Result<u32> {
    let id = unsafe { RegisterClipboardFormatW(w!("application/x-mindlite-subtree")) };
    if id == 0 { return Err("无法注册剪贴板格式。".into()); }
    Ok(id)
}

fn read_memory(memory: HGLOBAL) -> Result<String> {
    unsafe {
        let bytes = GlobalSize(memory);
        if !(2..=MAX_TEXT).contains(&bytes) { return Err("剪贴板文字过大或格式无效。".into()); }
        let data = GlobalLock(memory).cast::<u16>();
        if data.is_null() { return Err("无法读取剪贴板。".into()); }
        let slice = std::slice::from_raw_parts(data, bytes / 2);
        let length = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        let text = String::from_utf16_lossy(&slice[..length]);
        let _ = GlobalUnlock(memory);
        Ok(text)
    }
}

struct Memory(HGLOBAL);
impl Drop for Memory {
    fn drop(&mut self) { unsafe { let _ = GlobalFree(Some(self.0)); } }
}
impl Memory {
    fn new(text: &str) -> Result<Self> {
        let len = text.encode_utf16().take(MAX_TEXT / 2).count() + 1;
        if len * 2 > MAX_TEXT { return Err("复制内容过大，请选择较小的子树。".into()); }
        unsafe {
            let memory = Self(GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, len * 2).map_err(|_| "剪贴板内存分配失败。")?);
            let data = GlobalLock(memory.0).cast::<u16>();
            if data.is_null() { return Err("无法写入剪贴板。".into()); }
            for (i, c) in text.encode_utf16().enumerate() { data.add(i).write(c); }
            let _ = GlobalUnlock(memory.0);
            Ok(memory)
        }
    }
    fn publish(self, format: u32) -> Result<()> {
        unsafe { SetClipboardData(format, Some(HANDLE(self.0.0))) }.map_err(|_| "无法更新剪贴板，请重试。")?;
        std::mem::forget(self); // Windows owns this allocation now.
        Ok(())
    }
}

/// Read Unicode text and optional MindLite subtree JSON. Treat both as untrusted.
pub fn clipboard_read(owner: HWND) -> Result<(String, Option<String>)> {
    let format = private_format()?;
    let clipboard = Clipboard::open(owner)?;
    Ok((clipboard.get(UNICODE_TEXT)?.unwrap_or_default(), clipboard.get(format)?))
}

/// Publish plain text and optionally a subtree in the same clipboard session.
pub fn clipboard_write(owner: HWND, text: &str, json: Option<&str>) -> Result<()> {
    let format = private_format()?;
    let plain = Memory::new(text)?;
    let tree = json.map(Memory::new).transpose()?;
    let _clipboard = Clipboard::open(owner)?;
    unsafe { EmptyClipboard() }.map_err(|_| "无法更新剪贴板，请重试。")?;
    plain.publish(UNICODE_TEXT)?;
    if let Some(tree) = tree { tree.publish(format)?; }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sandbox(run: impl FnOnce(Files)) {
        let base = std::env::current_dir().unwrap().join("target").join(format!("files-{}-{}",
            std::process::id(), NEXT_TEMP.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&base).unwrap();
        run(Files::with_base(base.clone(), None));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn names_and_extensions() {
        assert_eq!(suggested(" .a\\/:*?\"<>|\nb. ", "svg"), "ab.svg");
        for name in ["", "...", "con", "Prn", "AUX", "nul", "COM1", "lpt1"] {
            assert_eq!(suggested(name, "mm"), "思维导图.mm");
        }
        assert_eq!(suggested(&"😀".repeat(51), "png"), format!("{}.png", "😀".repeat(50)));
        sandbox(|f| {
            for (name, expected) in [("x","x.mm"), ("x.MM","x.MM")] {
                assert_eq!(with_extension(HWND::default(), f.dir.join(name), "mm").unwrap(), f.dir.join(expected));
            }
            assert!(with_extension(HWND::default(), f.dir.join("x."), "mm").is_err());
        });
    }

    #[test]
    fn startup_save_and_recover() {
        sandbox(|mut f| {
            let owner = HWND::default();
            assert!(f.startup().unwrap().is_none());
            let snapshot = crate::model::Doc::blank().to_json();
            f.checkpoint(Some(&snapshot)).unwrap();
            let path = f.dir.join("原.mindlite");
            fs::write(&path, &snapshot).unwrap();
            f.startup = Some(path.clone());
            let doc = f.startup().unwrap().unwrap();
            assert!(!doc.recovery && doc.parse().is_ok() && f.current().is_none());
            f.set_current(doc.path);
            let xml = "<?xml version=\"1.0\"?><map version=\"1\"><node TEXT=\"a\"/></map>";
            assert_eq!(f.save(owner, xml, false, "").unwrap(), Some(path.clone()));
            assert!(f.save(owner, "invalid", false, "").is_err());
            assert!(f.write_export(&path, b"bad").is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), xml);
            f.write_export(&f.dir.join("x.png"), &[0,255]).unwrap();
            assert_eq!(f.current(), Some(path.as_path()));
            assert!(f.startup().unwrap().unwrap().path.is_none());
            let mm = path.with_extension("mm");
            f.set_current(Some(mm.clone()));
            f.checkpoint(Some(&snapshot)).unwrap();
            let doc = f.startup().unwrap().unwrap();
            assert!(doc.recovery && doc.parse().is_ok());
            assert_eq!(doc.path, Some(mm));
            let record = f.dir.join("recovery.mindlite");
            fs::write(&record, r#"{"content":"abc","path":"relative","recoveryVersion":1}"#).unwrap();
            assert!(f.startup().unwrap().unwrap().path.is_none());
            fs::write(record, &snapshot).unwrap();
            assert_eq!(f.startup().unwrap().unwrap().content, snapshot);
            f.checkpoint(None).unwrap();
            f.checkpoint(None).unwrap();
            assert!(f.startup().unwrap().is_none());
        });
    }

    #[test]
    fn limits_and_utf8() {
        for (kind, mb) in [(Export::Mm,128), (Export::Svg,128), (Export::Png,96)] {
            assert!(kind.extension(mb << 20).is_ok());
            assert!(kind.extension((mb << 20) + 1).is_err());
        }
        sandbox(|mut f| {
            let big = "x".repeat(MAX_DOCUMENT as usize + 1);
            assert!(f.checkpoint(Some(&big)).is_err());
            assert_eq!(f.save(HWND::default(), &big, false, "").unwrap_err(), "文档超过 20 MB 保存限制。");
            let path = f.dir.with_extension("txt");
            fs::write(&path, "图").unwrap();
            assert_eq!(read_document_limited(&path, 3).unwrap(), "图");
            assert_eq!(read_document_limited(&path, 2).unwrap_err(), "文件超过读取大小限制。");
            fs::write(&path, [255]).unwrap();
            assert!(read_document(path).is_err());
        });
    }

    #[test]
    fn failed_replace_preserves_original() {
        use std::os::windows::fs::OpenOptionsExt;
        sandbox(|f| {
            let path = f.dir.with_extension("mm");
            atomic_write(&path, b"before").unwrap();
            let lock = OpenOptions::new().read(true).share_mode(1).open(&path).unwrap();
            assert!(atomic_write(&path, b"after").is_err());
            drop(lock);
            assert_eq!(fs::read(&path).unwrap(), b"before");
            assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        });
    }

    #[test]
    fn migrate_once_and_preserve_unreadable_chart() {
        sandbox(|f| {
            assert!(f.load_flowchart().unwrap().is_none());
            let db = f.dir.join("WebView/EBWebView/Default/Local Storage/leveldb");
            fs::create_dir_all(&db).unwrap();
            let key = b"_http://mindlite.localhost\0\x01mindlite.flowchart.v1";
            let mut batch = vec![0; 12];
            batch[8] = 1;
            batch.extend([1, key.len() as u8]);
            batch.extend(key);
            batch.extend(b"\x03\x01{}");
            let mut record = vec![0,0,0,0,batch.len() as u8,0,1];
            record.extend(batch);
            fs::write(db.join("000003.log"), &record).unwrap();
            assert!(f.load_flowchart().is_err());
            assert!(!f.dir.join("flowchart.json").exists());
            let sum = crate::legacy::crc(&record[6..]);
            record[..4].copy_from_slice(&sum.to_le_bytes());
            fs::write(db.join("000003.log"), record).unwrap();
            assert_eq!(f.load_flowchart().unwrap().as_deref(), Some("{}"));
            let path = f.dir.join("flowchart.json");
            assert_eq!(fs::read(&path).unwrap(), b"{}");
            f.save_flowchart("[]").unwrap();
            assert_eq!(f.load_flowchart().unwrap().as_deref(), Some("[]"));
            fs::write(&path, [255]).unwrap();
            assert!(f.load_flowchart().is_err());
            assert_eq!(fs::read(path).unwrap(), [255]);
        });
    }

    #[test]
    fn startup_log() {
        sandbox(|f| {
            let path = start_log(&f.dir);
            append_log(&path, "启动完成");
            let text = fs::read_to_string(&path).unwrap();
            assert!(text.starts_with("MindLite startup diagnostics\n") && text.contains("process="));
            assert!(text.contains("启动完成"));
            assert!(!fs::read_to_string(start_log(&f.dir)).unwrap().contains("启动完成"));
        });
    }

    #[test]
    fn clipboard_memory() {
        assert_eq!(private_format().unwrap(), private_format().unwrap());
        for text in ["", "中文😀", r#"{"roots":[]}"#, "a\0b"] {
            let mem = Memory::new(text).unwrap();
            assert_eq!(read_memory(mem.0).unwrap(), text.split('\0').next().unwrap());
        }
        assert!(Memory::new(&"a".repeat(MAX_TEXT / 2)).is_err());
    }
}
