
use wasmtime::{Config, Engine, Linker, Module, Store};
// use wasmtime_wasi::{p1::WasiP1Ctx, p2::pipe::{MemoryInputPipe, MemoryOutputPipe}, DirPerms, FilePerms, WasiCtxBuilder};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // let wasi = WasiCtxBuilder::new()
    //     .preopened_dir("/tmp/sbx", "/work", DirPerms::all(), FilePerms::all())?
    //     // no .inherit_network() => no network
    //     .build_p1();

    Ok(())
}



// fn run_py(engine: &Engine, module: &Module, code: &str) -> wasmtime::Result<(String, String)> {
//     let out = MemoryOutputPipe::new(1 << 20);   // caps stdout at 1 MiB
//     let err = MemoryOutputPipe::new(1 << 16);

//     let wasi: WasiP1Ctx = WasiCtxBuilder::new()
//         .args(&["python", "-I", "-S", "-"])            // isolated mode, no site, code from stdin
//         .env("PYTHONHOME", "/usr/local")                // adjust to where your build expects stdlib
//         .stdin(MemoryInputPipe::new(code.as_bytes().to_vec()))
//         .stdout(out.clone())
//         .stderr(err.clone())
//         .preopened_dir("./py-stdlib", "/usr/local", DirPerms::READ, FilePerms::READ)?
//         .preopened_dir(job_dir()?, "/job", DirPerms::all(), FilePerms::all())? // optional scratch
//         .build_p1();

//     let mut store = Store::new(engine, wasi);
//     store.set_fuel(2_000_000_000)?;
//     store.set_epoch_deadline(1);                        // timeout via engine.increment_epoch() from a timer thread

//     let mut linker = Linker::new(engine);
//     wasmtime_wasi::p1::add_to_linker_sync(&mut linker, |s| s)?;
//     let inst = linker.instantiate(&mut store, module)?;
//     let _ = inst.get_typed_func::<(), ()>(&mut store, "_start")?.call(&mut store, ()); // exit codes surface as errors

//     Ok((String::from_utf8_lossy(&out.contents()).into(), String::from_utf8_lossy(&err.contents()).into()))
// }