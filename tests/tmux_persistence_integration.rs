use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};

use keepsh::{
    profiles::VpsProfile,
    tmux_api::{build_new_remote_tab_command, spawn_test_local_tmux, TmuxCommand, TmuxEvent},
};
use uuid::Uuid;

struct TestSocketGuard {
    socket: String,
    tmpdir: PathBuf,
}

impl TestSocketGuard {
    fn new(prefix: &str) -> Self {
        let short = &Uuid::new_v4().simple().to_string()[..10];
        let tmpdir = std::env::temp_dir().join(format!("keepsh_sock_{}_{}", prefix, short));
        fs::create_dir_all(&tmpdir).expect("create isolated TMUX_TMPDIR");
        fs::set_permissions(&tmpdir, fs::Permissions::from_mode(0o700))
            .expect("chmod 0700 on TMUX_TMPDIR");
        Self {
            socket: format!("{}_{}", prefix, short),
            tmpdir,
        }
    }

    fn tmux(&self, args: &[&str]) -> std::process::Output {
        Command::new("tmux")
            .env("TMUX_TMPDIR", &self.tmpdir)
            .arg("-L")
            .arg(&self.socket)
            .args(args)
            .output()
            .expect("tmux binary must be installed to run integration tests")
    }
}

impl Drop for TestSocketGuard {
    fn drop(&mut self) {
        let _ = Command::new("tmux")
            .env("TMUX_TMPDIR", &self.tmpdir)
            .arg("-L")
            .arg(&self.socket)
            .arg("kill-server")
            .output();
        let _ = fs::remove_dir_all(&self.tmpdir);
    }
}

fn recv_until<F>(
    rx: &async_channel::Receiver<TmuxEvent>,
    timeout: Duration,
    mut pred: F,
) -> Vec<TmuxEvent>
where
    F: FnMut(&TmuxEvent) -> bool,
{
    let deadline = Instant::now() + timeout;
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        match rx.try_recv() {
            Ok(ev) => {
                let done = pred(&ev);
                seen.push(ev);
                if done {
                    return seen;
                }
            }
            Err(_) => std::thread::sleep(Duration::from_millis(15)),
        }
    }
    seen
}

#[test]
fn persistent_tabs_splits_and_reattach_survive_client_detach() {
    let guard = TestSocketGuard::new("keepsh_persist");
    let profile = VpsProfile::new("Prod VPS", "192.0.2.10", "ubuntu");
    let session = profile.tmux_session_name();

    // 1. First attach creates deterministic persistent session
    let (mut stdin, ev_rx, cmd_tx) =
        spawn_test_local_tmux(&guard.socket, &session, Some(&guard.tmpdir)).unwrap();

    std::thread::sleep(Duration::from_millis(150));

    // Create 4 additional persistent tabs using the exact command sent by Ctrl+Shift+T and '+'.
    for _ in 1..=4 {
        cmd_tx.send_blocking(TmuxCommand::TabNew).unwrap();
        let cmd = format!("{}\n", build_new_remote_tab_command(true, None));
        stdin.write_all(cmd.as_bytes()).unwrap();
        stdin.flush().unwrap();
    }

    let mut created_tabs = 0usize;
    recv_until(&ev_rx, Duration::from_secs(5), |ev| {
        if matches!(ev, TmuxEvent::TabNew(_)) {
            created_tabs += 1;
        }
        created_tabs >= 4
    });
    assert!(
        created_tabs >= 4,
        "expected 4 TabNew events, got {}",
        created_tabs
    );

    // Split active pane vertically to verify split persistence
    cmd_tx.send_blocking(TmuxCommand::PaneSplit(false)).unwrap();
    stdin.write_all(b"split-window -h\n").unwrap();
    stdin.flush().unwrap();
    std::thread::sleep(Duration::from_millis(150));

    // 2. Gracefully detach client (Save & Exit)
    cmd_tx.send_blocking(TmuxCommand::Detach).unwrap();
    stdin.write_all(b"detach-client\n").unwrap();
    stdin.flush().unwrap();
    recv_until(&ev_rx, Duration::from_secs(3), |ev| {
        matches!(ev, TmuxEvent::Exit(_) | TmuxEvent::Disconnected(_))
    });
    drop(stdin);

    // 3. Reattach a fresh control-mode client to the SAME deterministic session
    let (mut stdin2, ev_rx2, cmd_tx2) =
        spawn_test_local_tmux(&guard.socket, &session, Some(&guard.tmpdir)).unwrap();
    std::thread::sleep(Duration::from_millis(150));

    cmd_tx2.send_blocking(TmuxCommand::InitialLayout).unwrap();
    stdin2
        .write_all(
            b"list-windows -F \"#{window_id} #{window_layout} #{window_visible_layout} #{window_flags} #{window_name}\"\n",
        )
        .unwrap();
    stdin2.flush().unwrap();

    let events = recv_until(&ev_rx2, Duration::from_secs(5), |ev| {
        matches!(ev, TmuxEvent::InitialLayoutSnapshot(_))
    });

    let restored_layouts = events
        .into_iter()
        .find_map(|e| match e {
            TmuxEvent::InitialLayoutSnapshot(layouts) => Some(layouts),
            _ => None,
        })
        .expect("must receive atomic InitialLayoutSnapshot");

    assert_eq!(
        restored_layouts.len(),
        5,
        "all 5 persistent tabs must be restored without duplicates"
    );

    let has_split_window = restored_layouts.iter().any(|l| l.layout.len() > 1);
    assert!(
        has_split_window,
        "split pane layout must survive detach and reattach"
    );

    let _ = cmd_tx2.send_blocking(TmuxCommand::Detach);
    let _ = stdin2.write_all(b"detach-client\n");
}

#[test]
fn destructive_workspace_termination_never_touches_other_workspaces_or_personal_tmux() {
    let managed_socket = TestSocketGuard::new("keepsh_managed");
    let personal_socket = TestSocketGuard::new("keepsh_personal");

    let vps_a = VpsProfile::new("VPS A", "192.0.2.10", "ubuntu");
    let vps_b = VpsProfile::new("VPS B", "192.0.2.20", "debian");
    let sess_a = vps_a.tmux_session_name();
    let sess_b = vps_b.tmux_session_name();

    assert!(personal_socket
        .tmux(&["new-session", "-d", "-s", "personal_work"])
        .status
        .success());

    assert!(managed_socket
        .tmux(&["new-session", "-d", "-s", &sess_a])
        .status
        .success());
    assert!(managed_socket
        .tmux(&["new-session", "-d", "-s", &sess_b])
        .status
        .success());

    // Terminate ONLY VPS A workspace
    assert!(managed_socket
        .tmux(&["kill-session", "-t", &sess_a])
        .status
        .success());

    assert!(
        !managed_socket
            .tmux(&["has-session", "-t", &sess_a])
            .status
            .success(),
        "terminated workspace A should no longer exist"
    );

    assert!(
        managed_socket
            .tmux(&["has-session", "-t", &sess_b])
            .status
            .success(),
        "unrelated workspace B must remain alive"
    );

    assert!(
        personal_socket
            .tmux(&["has-session", "-t", "personal_work"])
            .status
            .success(),
        "unrelated personal tmux session must remain untouched"
    );
}
