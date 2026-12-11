//! Prints the input/output interface of one or more ONNX graphs.
//!
//! ```text
//! cargo run -p dd-inference --example sam_io -- <model.onnx> [more.onnx ...]
//! ```
//!
//! Used to pin the SAM-style encoder/decoder contract before writing the segmenter:
//! tensor names, element types and shapes must be read from the file, not assumed.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.is_empty() {
        return Err("usage: sam_io <model.onnx> [more.onnx ...]".into());
    }
    let environment = ort::init().with_name("dd-inference-io-probe").build()?;
    for path in paths {
        println!("{path}");
        let session = ort::session::Session::builder(&environment)?.commit_from_file(&path)?;
        for input in session.inputs() {
            println!("  in  {:<34} {:?}", input.name(), input.dtype());
        }
        for output in session.outputs() {
            println!("  out {:<34} {:?}", output.name(), output.dtype());
        }
    }
    Ok(())
}
