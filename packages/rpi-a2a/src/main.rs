use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    match rpi_a2a::standalone::run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rpi-a2a: {error}");
            ExitCode::FAILURE
        }
    }
}
