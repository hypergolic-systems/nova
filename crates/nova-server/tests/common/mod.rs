//! Shared by the end-to-end tests: a real `nova-server` process in a
//! scratch data directory.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use nova_scripted_client::{ScriptedClient, ServerProcess, TopicProbe};

pub struct TestServer {
    pub process: ServerProcess,
    pub data_dir: PathBuf,
}

static NEXT: AtomicU32 = AtomicU32::new(0);

impl TestServer {
    /// Start the server as the mod would: no `--dev`, random token, random
    /// ports, a pipe on stdin.
    pub fn start(extra_args: &[&str]) -> Self {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let data_dir = std::env::temp_dir().join(format!("nova-server-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data_dir);
        let mut args = vec!["--data-dir", data_dir.to_str().expect("utf-8 temp dir")];
        args.extend_from_slice(extra_args);
        let process = ServerProcess::spawn(Path::new(env!("CARGO_BIN_EXE_nova-server")), &args).expect("start nova-server");
        TestServer { process, data_dir }
    }

    pub fn client(&self) -> ScriptedClient {
        let a = &self.process.announcement;
        ScriptedClient::connect(&a.control, &a.token).expect("control connection")
    }

    pub fn probe(&self) -> TopicProbe {
        let a = &self.process.announcement;
        TopicProbe::connect(&a.topics, &a.token).expect("topic connection")
    }

    pub fn quicksave_path(&self) -> PathBuf {
        self.data_dir.join("saves").join("quicksave.nvs")
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.process.close_stdin();
        let _ = self.process.wait_exit(std::time::Duration::from_millis(500));
        let _ = std::fs::remove_dir_all(&self.data_dir);
    }
}

pub fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}
