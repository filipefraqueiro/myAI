// #[tokio::main]
// async fn main() -> Result<()> {
//     // Usage: local-llm [model_url] [prompt]
//     let mut args = std::env::args().skip(1);
//     let url = args.next();
//     let prompt = args
//         .next()
//         .unwrap_or_else(|| "Explain what a KV cache is in two sentences.".into());

//     // On mobile, pass the app's private data dir instead.
//     let models_dir = PathBuf::from("models");

//     let path = download_model(&url, &models_dir, |done, total| match total {
//         Some(t) => eprint!("\rdownloading: {:.1}%", done as f64 / t as f64 * 100.0),
//         None => eprint!("\rdownloading: {} MB", done / 1_000_000),
//     })
//     .await?;
//     eprintln!("\nmodel: {}", path.display());

//     // Inference is blocking and CPU/GPU heavy: keep it off the async runtime.
//     tokio::task::spawn_blocking(move || -> Result<()> {
//         let engine = Engine::load(&path)?;
//         engine.generate(&prompt, 256, &AtomicBool::new(false), |piece| {
//             print!("{piece}");
//             let _ = std::io::stdout().flush();
//         })?;
//         println!();
//         Ok(())
//     })
//     .await??;

//     Ok(())
// }
