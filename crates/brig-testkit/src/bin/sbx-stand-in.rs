use std::process::ExitCode;

fn main() -> anyhow::Result<ExitCode> {
    brig_testkit::answer_sbx_call()
}
