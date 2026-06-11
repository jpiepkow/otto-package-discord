use otto_extension_sdk::channel::METHOD_CHANNEL_SEND;
use otto_extension_sdk::protocol::{
    METHOD_HANDSHAKE, METHOD_HEALTH, METHOD_SETUP_CHECKS_RUN, METHOD_SHUTDOWN,
};
use otto_extension_sdk::rpc::framing::{read_rpc_frame, write_rpc_frame};
use serde_json::{Value, json};
use std::process::Stdio;
use tokio::io::AsyncWriteExt;
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

const PACKAGE_ID: &str = "com.otto.discord";
const PROVIDER_BINDING_ID: &str = "00000000-0000-0000-0000-000000000031";
const RUN_ID: &str = "00000000-0000-0000-0000-000000000032";
const GRANT_ID: &str = "00000000-0000-0000-0000-000000000033";
const SETUP_CHECK_ID: &str = "setup.default.channel.discord.ready";

#[tokio::test]
async fn discord_provider_binary_fake_mode_speaks_extension_json_rpc() -> anyhow::Result<()> {
    let mut process = spawn_provider()?;

    assert_eq!(
        request(
            &mut process.stdin,
            &mut process.stdout,
            1,
            METHOD_HANDSHAKE,
            Some(json!({
                "protocol_version": "otto.extension.rpc.v1",
                "package_id": PACKAGE_ID
            })),
        )
        .await?["result"]["package_id"],
        PACKAGE_ID
    );
    assert_eq!(
        request(
            &mut process.stdin,
            &mut process.stdout,
            2,
            METHOD_HEALTH,
            None,
        )
        .await?["result"]["healthy"],
        true
    );

    let setup = request(
        &mut process.stdin,
        &mut process.stdout,
        3,
        METHOD_SETUP_CHECKS_RUN,
        Some(json!({ "setup_check_id": SETUP_CHECK_ID })),
    )
    .await?;
    assert_eq!(setup["result"]["ok"], true);
    assert_eq!(setup["result"]["details"]["provider"], "discord_channel");

    let send = request(
        &mut process.stdin,
        &mut process.stdout,
        4,
        METHOD_CHANNEL_SEND,
        Some(json!({
            "run_id": RUN_ID,
            "grant_id": GRANT_ID,
            "target": {
                "provider_binding_id": PROVIDER_BINDING_ID,
                "channel_ref": "channel-1",
                "thread_ref": null
            },
            "message": {
                "format": "plain_text",
                "body": "fake provider ping",
                "metadata": {}
            },
            "correlation_id": "correlation-1"
        })),
    )
    .await?;
    assert_eq!(send["result"]["correlation_id"], "correlation-1");

    shutdown(process).await
}

struct ProviderProcess {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
}

fn spawn_provider() -> anyhow::Result<ProviderProcess> {
    let mut child = Command::new(assert_cmd::cargo::cargo_bin("otto-channel-discord"))
        .arg("--fake")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let stdin = child.stdin.take().expect("provider stdin");
    let stdout = child.stdout.take().expect("provider stdout");
    Ok(ProviderProcess {
        child,
        stdin,
        stdout,
    })
}

async fn request(
    stdin: &mut ChildStdin,
    stdout: &mut ChildStdout,
    id: u64,
    method: &str,
    params: Option<Value>,
) -> anyhow::Result<Value> {
    let mut message = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method
    });
    if let Some(params) = params {
        message["params"] = params;
    }
    write_rpc_frame(stdin, &message).await?;
    Ok(read_rpc_frame(stdout, 64 * 1024).await?)
}

async fn shutdown(mut process: ProviderProcess) -> anyhow::Result<()> {
    let shutdown = request(
        &mut process.stdin,
        &mut process.stdout,
        999,
        METHOD_SHUTDOWN,
        Some(json!({ "reason": "test complete" })),
    )
    .await?;
    assert_eq!(shutdown["result"]["accepted"], true);
    process.stdin.shutdown().await?;
    let status = process.child.wait().await?;
    assert!(status.success());
    Ok(())
}
