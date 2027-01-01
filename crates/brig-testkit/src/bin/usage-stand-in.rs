#[tokio::main]
async fn main() -> anyhow::Result<()> {
    brig_testkit::stand_in_for_claude_codes_exports().await
}
