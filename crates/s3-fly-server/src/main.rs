#[tokio::main]
async fn main() -> anyhow::Result<()> {
    s3_fly_server::cli::run_cli("s3-fly-node").await
}
