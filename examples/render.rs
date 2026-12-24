//! render <document.mindlite> <out.png> <out.svg>: exports without a window, to compare by eye.
use mindlite_core::{export, formats, gfx::Gfx, layout::size, model::Doc};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let doc = Doc::from_json(&std::fs::read_to_string(&a[1]).unwrap()).unwrap();
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
    let gfx = Gfx::new().unwrap();
    let start = std::time::Instant::now();
    std::fs::write(&a[2], export::png(&gfx, &doc, 1.0).unwrap()).unwrap();
    println!("png {:?}", start.elapsed());
    std::fs::write(&a[3], formats::svg(&doc, &mut |n, root| size(n, root, &|t, s| gfx.advances(t, s))).unwrap().text).unwrap();
}