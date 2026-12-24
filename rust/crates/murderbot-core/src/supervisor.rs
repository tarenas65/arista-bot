//! Independent liveness checks. A quiet screen is never evidence of a hang.
use crate::{engine::BotEngine, i18n, models::AccountConfig};
use murderbot_adb::AdbClient;
use std::{
    collections::HashMap,
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{process::Command, time::timeout};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Health {
    Good,
    Unknown,
    Closed,
    NoAdb,
    Hung(u32),
    NoGame,
    Anr,
    Disconnected,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Open,
    Reconnect,
    Restart(u32),
    Game,
    RestartGame,
    Retry,
}
#[derive(Default)]
struct Watch {
    last: Option<Health>,
    count: u8,
    attempts: u8,
    next: u64,
    good: u8,
}
impl Watch {
    fn observe(&mut self, active: bool, h: Health, now: u64) -> Option<Action> {
        if !active {
            *self = Self::default();
            return None;
        }
        if h == Health::Good {
            self.count = 0;
            self.good = self.good.saturating_add(1);
            if self.good >= 3 {
                *self = Self::default();
            }
            return None;
        }
        self.good = 0;
        if self.last != Some(h) {
            self.last = Some(h);
            self.count = 0;
        }
        if now < self.next || h == Health::Unknown {
            return None;
        }
        self.count = self.count.saturating_add(1);
        let (threshold, act) = match h {
            Health::Closed => (2, Action::Open),
            Health::NoAdb => (2, Action::Reconnect),
            Health::Hung(pid) => (4, Action::Restart(pid)),
            Health::NoGame => (2, Action::Game),
            Health::Anr => (3, Action::RestartGame),
            Health::Disconnected => (2, Action::Retry),
            _ => return None,
        };
        if self.count < threshold {
            return None;
        }
        self.count = 0;
        let base = if matches!(act, Action::Open | Action::Restart(_)) {
            120
        } else {
            45
        };
        self.next = now + (base << self.attempts.min(4)).min(900);
        self.attempts = self.attempts.saturating_add(1);
        Some(act)
    }
}

#[derive(serde::Deserialize, Debug)]
struct Player {
    name: String,
    pid: u32,
    hung: bool,
}
async fn powershell(code: &str) -> Option<String> {
    let mut cmd = Command::new("powershell.exe");
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let out = timeout(
        Duration::from_secs(18),
        cmd.kill_on_drop(true)
            .args(["-NoProfile", "-NonInteractive", "-Command", code])
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}
async fn players() -> Option<Vec<Player>> {
    let result = powershell(
        r#"
$ErrorActionPreference='Stop'
$rows=@(Get-CimInstance Win32_Process -Filter "Name='HD-Player.exe'" | ForEach-Object {
 if (!$_.CommandLine) {throw 'unknown instance'}
 $p=Get-Process -Id $_.ProcessId
 $name='Nougat32'
 if ($_.CommandLine -match '(?:^|\s)--instance(?:\s+|=)"?([\w-]+)') {$name=$Matches[1]}
 [pscustomobject]@{name=$name;pid=$p.Id;hung=($p.MainWindowHandle -ne 0 -and !$p.Responding)}
})
ConvertTo-Json -Compress -InputObject $rows
"#,
    )
    .await?;
    serde_json::from_str(&result).ok()
}

fn diagnosis(player: Option<&Player>, android: Health) -> Health {
    match (player, android) {
        (None, Health::NoAdb) => Health::Closed,
        (Some(p), Health::NoAdb) if p.hung => Health::Hung(p.pid),
        (Some(p), Health::Good) if p.hung => Health::Hung(p.pid),
        _ => android,
    }
}
const PKG: &str = "com.topgamesinc.evony";
async fn probe(cli: &AdbClient) -> Health {
    let cmd="if [ \"$(getprop sys.boot_completed)\" != 1 ]; then echo booting; elif pidof com.topgamesinc.evony >/dev/null; then echo running; dumpsys window windows | grep mCurrentFocus; dumpsys activity processes com.topgamesinc.evony | grep -i 'notResponding=true'; else echo stopped; fi";
    let Ok(Ok(out)) = timeout(Duration::from_secs(10), cli.shell(cmd)).await else {
        return Health::NoAdb;
    };
    match out.trim().lines().next().map(str::trim) {
        Some("stopped") => Health::NoGame,
        Some("running") if out.to_ascii_lowercase().contains("notresponding=true") => Health::Anr,
        Some("running") if out.contains("com.uncube.launcher3/") || out.contains("com.bluestacks.launcher/") => Health::NoGame,
        Some("running") => Health::Good,
        Some("booting") => Health::Unknown,
        _ => Health::NoAdb,
    }
}

pub(crate) fn retry_button(ts: &[i18n::OcrToken]) -> Option<(i32, i32)> {
    let low = i18n::join_tokens(ts).replace(' ', "");
    if [
        "otrodispositivo",
        "anotherdevice",
        "otherdevice",
        "iniciadosesion",
        "someonelogin",
        "loggedin",
        "account",
        "cuenta",
        "purchase",
        "comprar",
    ]
    .iter()
    .any(|s| low.contains(s))
    {
        return None;
    }
    if ![
        "disconnected",
        "desconectado",
        "networkerror",
        "errordered",
        "connectionlost",
        "conexionperdida",
    ]
    .iter()
    .any(|s| low.contains(s))
    {
        return None;
    }
    let mut buttons = ts.iter().filter(|t| {
        t.conf >= 0.85
            && matches!(
                i18n::normalize(&t.text).as_str(),
                "reconnect" | "reconectar" | "retry" | "reintentar"
            )
    });
    let t = buttons.next()?;
    buttons.next().is_none().then_some((t.x, t.y))
}

async fn open_player(name: &str) -> bool {
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return false;
    }
    for path in [
        r"C:\Program Files\BlueStacks_nxt\HD-Player.exe",
        r"C:\Program Files (x86)\BlueStacks_nxt\HD-Player.exe",
    ] {
        if std::path::Path::new(path).is_file() {
            return Command::new(path)
                .args(["--instance", name])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .is_ok();
        }
    }
    false
}
impl BotEngine {
    async fn supervising(&self, a: &AccountConfig) -> bool {
        let st = self.state.read().await;
        !st.config.dry_run
            && st.accounts.get(&a.id).is_some_and(|cur| {
                cur.corriendo
                    && cur.device == a.device
                    && cur.puerto == a.puerto
                    && cur.evony_pkg == PKG
            })
    }
    async fn recover_player(&self, a: &AccountConfig, name: &str, action: Action) -> bool {
        let _guard = self.lock_device(&a.id).await;
        if !self.supervising(a).await {
            return false;
        }
        let cli = AdbClient::new(&a.device);
        let Some(list) = players().await else {
            return false;
        };
        let p = list.iter().find(|p| p.name == name);
        let current = diagnosis(p, probe(&cli).await);
        if !self.supervising(a).await {
            return false;
        }
        match action {
            Action::Open if current == Health::Closed => open_player(name).await,
            Action::Restart(pid) if current == Health::Hung(pid) => {
                // Revalidate the exact PID and hung window. Never stop the shared ADB server.
                let script = format!(
                    r#"$p=Get-Process -Id {pid} -ErrorAction Stop; if ($p.ProcessName -ne 'HD-Player' -or $p.Responding -or !$p.MainWindowHandle) {{exit 1}}; $p.Kill(); if (!$p.WaitForExit(10000)) {{exit 1}}"#
                );
                if powershell(&script).await.is_none() {
                    return false;
                }
                tokio::time::sleep(Duration::from_secs(4)).await;
                let Some(list) = players().await else {
                    return false;
                };
                if list.iter().any(|p| p.name == name) {
                    return true;
                }
                self.supervising(a).await && open_player(name).await
            }
            Action::Reconnect if current == Health::NoAdb => {
                matches!(timeout(Duration::from_secs(10),cli.connect_device()).await,Ok(Ok(s)) if s.contains("connected to"))
            }
            Action::Game | Action::RestartGame
                if current == Health::NoGame
                    || (current == Health::Anr && action == Action::RestartGame) =>
            {
                if current == Health::Anr {
                    if cli
                        .shell("am force-stop com.topgamesinc.evony")
                        .await
                        .is_err()
                        || !self.supervising(a).await
                    {
                        return false;
                    }
                }
                matches!(cli.shell("monkey -p com.topgamesinc.evony -c android.intent.category.LAUNCHER 1").await,Ok(s) if s.contains("Events injected: 1"))
            }
            Action::Retry if current == Health::Good => {
                let Ok((_, ts)) = self.fast_ocr(&cli, None).await else {
                    return false;
                };
                let Some((x, y)) = retry_button(&ts) else {
                    return false;
                };
                self.supervising(a).await && cli.tap(x, y).await.is_ok()
            }
            _ => false,
        }
    }
    pub(crate) fn spawn_supervisor(self) {
        tokio::spawn(async move {
            let start = Instant::now();
            let mut watches = HashMap::<u16, Watch>::new();
            let mut alerts = Alerts::default();
            loop {
                tokio::time::sleep(Duration::from_secs(20)).await;
                let active = {
                    let st = self.state.read().await;
                    st.accounts
                        .values()
                        .filter(|a| {
                            !st.config.dry_run
                                && a.corriendo
                                && a.evony_pkg == PKG
                                && a.device == format!("127.0.0.1:{}", a.puerto)
                        })
                        .cloned()
                        .collect::<Vec<_>>()
                };
                watches.retain(|port, _| active.iter().any(|a| a.puerto == *port));
                if active.is_empty() {
                    continue;
                }
                let Some(list) = players().await else {
                    continue;
                };
                let instances = murderbot_adb::discover_bluestacks(None, false);
                let mut jobs = tokio::task::JoinSet::new();
                for a in active {
                    let mut matching = instances.iter().filter(|i| i.adb_port == a.puerto);
                    let Some(i) = matching.next() else { continue };
                    if matching.next().is_some() {
                        continue;
                    }
                    let name = i.instance_id.clone();
                    let player = list.iter().find(|p| p.name == name);
                    let cli = AdbClient::new(&a.device);
                    let p = player.map(|p| Player {
                        name: p.name.clone(),
                        pid: p.pid,
                        hung: p.hung,
                    });
                    jobs.spawn(async move {
                        let h = diagnosis(p.as_ref(), probe(&cli).await);
                        (a, name, h)
                    });
                }
                let mut jobs_recover = tokio::task::JoinSet::new();
                while let Some(Ok((a, name, mut h))) = jobs.join_next().await {
                    let active = self.supervising(&a).await;
                    if h == Health::Good
                        && self
                            .state
                            .read()
                            .await
                            .runtime
                            .get(&a.id)
                            .is_some_and(|r| r.desconectada)
                    {
                        h = Health::Disconnected
                    }
                    let Some(act) = watches.entry(a.puerto).or_default().observe(
                        active,
                        h,
                        start.elapsed().as_secs(),
                    ) else {
                        continue;
                    };
                    if !self.supervising(&a).await {
                        continue;
                    }
                    let engine = self.clone();
                    let notify = alerts.reserve(a.puerto, h, start.elapsed().as_secs(), active);
                    jobs_recover.spawn(async move {
                        if !engine.supervising(&a).await {
                            return;
                        }
                        let outcome = timeout(
                            Duration::from_secs(90),
                            engine.recover_player(&a, &name, act),
                        )
                        .await;
                        if !engine.supervising(&a).await {
                            return;
                        }
                        let status = if matches!(outcome, Ok(true)) {
                            "recuperación solicitada"
                        } else {
                            "recuperación sin confirmar"
                        };
                        engine.state.write().await.pidof_cache.remove(&a.id);
                        let msg = format!("{} · {} · {status}", a.nombre, description(h));
                        engine.log(&a.nombre, format!("[Supervisión] {msg}")).await;
                        if notify && telegram_enabled() && !send_telegram(&msg).await {
                            engine
                                .log(&a.nombre, "⚠ Telegram no confirmó el aviso")
                                .await;
                        }
                    });
                }
                while jobs_recover.join_next().await.is_some() {}
            }
        });
    }
}

#[derive(Default)]
struct Alerts(HashMap<u16, u64>);
impl Alerts {
    fn reserve(&mut self, port: u16, h: Health, now: u64, active: bool) -> bool {
        if !active
            || matches!(h, Health::Good | Health::Unknown)
            || self.0.get(&port).is_some_and(|until| now < *until)
        {
            return false;
        }
        self.0.insert(port, now + 900);
        true
    }
}
fn description(h: Health) -> &'static str {
    match h {
        Health::Closed => "emulador cerrado",
        Health::NoAdb => "ADB no responde",
        Health::Hung(_) => "ventana bloqueada",
        Health::NoGame => "Evony cerrado",
        Health::Anr => "Evony no responde",
        Health::Disconnected => "sesión desconectada",
        _ => "estado pendiente",
    }
}
fn telegram_enabled() -> bool {
    std::env::var_os("LOCALAPPDATA").is_some_and(|p| {
        std::path::PathBuf::from(p)
            .join("AristaBot/telegram.xml")
            .is_file()
    })
}
// The credential is decrypted by Windows for this user only. Never pass it on the command line.
async fn send_telegram(msg: &str) -> bool {
    let mut cmd = Command::new("powershell.exe");
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let script = r#"
 $ErrorActionPreference='Stop'
 try {
   $cfg=Import-Clixml -LiteralPath (Join-Path $env:LOCALAPPDATA 'AristaBot\telegram.xml')
   if ($cfg.UserName -notmatch '^[1-9][0-9]{3,18}$'){exit 1}
   $key=$cfg.GetNetworkCredential().Password
   if($key -notmatch '^[0-9]+:[a-zA-Z0-9_-]+$'){exit 1}
   $body=@{chat_id=$cfg.UserName; text=("Arista: "+$env:ARISTA_ALERT)} | ConvertTo-Json -Compress
   $r=Invoke-RestMethod -Uri ("https://api.telegram.org/bot"+$key+"/sendMessage") -Method Post -Body ([Text.Encoding]::UTF8.GetBytes($body)) -ContentType 'application/json' -MaximumRedirection 0 -TimeoutSec 10
   if(!$r.ok){exit 1}
 }catch{exit 1}
 "#;
    matches!(timeout(Duration::from_secs(18),cmd.kill_on_drop(true).env("ARISTA_ALERT",msg)
   .args(["-NoProfile","-NonInteractive","-Command",script]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status()).await,Ok(Ok(result)) if result.success())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Fake {
        watch: Watch,
        actions: Vec<Action>,
        now: u64,
        alerts: Alerts,
        messages: Vec<String>,
    }
    impl Fake {
        fn tick(&mut self, h: Health, running: bool, dry: bool) {
            let active = running && !dry;
            if let Some(a) = self.watch.observe(active, h, self.now) {
                self.actions.push(a);
                if self.alerts.reserve(5555, h, self.now, active) {
                    self.messages.push(description(h).into());
                }
            }
            self.now += 20;
        }
    }
    #[test]
    fn closed_boot_and_game() {
        let mut f = Fake::default();
        for h in [
            Health::Closed,
            Health::Closed,
            Health::Closed,
            Health::Unknown,
            Health::Unknown,
            Health::Unknown,
            Health::Unknown,
            Health::NoGame,
            Health::NoGame,
            Health::Good,
            Health::Good,
            Health::Good,
        ] {
            f.tick(h, true, false)
        }
        assert_eq!(f.actions, [Action::Open, Action::Game]);
        assert_eq!(f.messages, ["emulador cerrado"]);
        assert_eq!(f.watch.attempts, 0);
    }
    #[test]
    fn no_restart_from_static_images_or_lost_adb() {
        let mut f = Fake::default();
        let p = Player {
            name: "Pie64".into(),
            pid: 3,
            hung: false,
        };
        for _ in 0..50 {
            f.tick(diagnosis(Some(&p), Health::Good), true, false)
        }
        assert!(f.actions.is_empty());
        for _ in 0..3 {
            f.tick(diagnosis(Some(&p), Health::NoAdb), true, false)
        }
        assert_eq!(f.actions, [Action::Reconnect]);
    }
    #[test]
    fn same_hung_pid_required() {
        let mut f = Fake::default();
        for pid in [1, 1, 1, 2, 2, 2, 2, 2, 2] {
            let p = Player {
                name: "Pie64".into(),
                pid,
                hung: true,
            };
            f.tick(diagnosis(Some(&p), Health::Good), true, false);
        }
        assert_eq!(f.actions, [Action::Restart(2)]);
    }
    #[test]
    fn no_automation_when_stopped_or_simulating() {
        let mut f = Fake::default();
        for h in [
            Health::Closed,
            Health::NoAdb,
            Health::NoGame,
            Health::Hung(4),
            Health::Anr,
            Health::Disconnected,
        ] {
            for _ in 0..8 {
                f.tick(h, true, true);
                f.tick(h, false, false)
            }
        }
        assert!(f.messages.is_empty() && f.actions.is_empty())
    }
    #[test]
    fn anr_reconnect_and_backoff() {
        for (h, a) in [
            (Health::Anr, Action::RestartGame),
            (Health::Disconnected, Action::Retry),
        ] {
            let mut f = Fake::default();
            for _ in 0..25 {
                f.tick(h, true, false)
            }
            assert!(
                f.actions.len() <= 4 && f.actions.len() > 1 && f.actions.iter().all(|v| *v == a)
            );
            assert_eq!(f.messages.len(), 1);
        }
    }
    #[test]
    fn telegram_isolated_by_instance_and_deduped() {
        let mut a = Alerts::default();
        assert!(a.reserve(5555, Health::Closed, 0, true));
        assert!(!a.reserve(5555, Health::NoAdb, 899, true));
        assert!(a.reserve(5556, Health::Anr, 899, true));
        assert!(a.reserve(5555, Health::Closed, 900, true));
        assert!(!a.reserve(5557, Health::NoGame, 901, false));
    }
    #[test]
    fn explicit_network_retry_only() {
        let t = |s: &str| i18n::OcrToken {
            text: s.into(),
            x: 7,
            y: 8,
            conf: 0.99,
        };
        assert_eq!(
            retry_button(&[t("Network error"), t("Retry")]),
            Some((7, 8))
        );
        assert_eq!(
            retry_button(&[t("Desconectado"), t("Reconectar")]),
            Some((7, 8))
        );
        assert_eq!(
            retry_button(&[t("Desconectado en otro dispositivo"), t("Reconectar")]),
            None
        );
        assert_eq!(retry_button(&[t("Disconnected"), t("OK")]), None);
        assert_eq!(retry_button(&[t("Retry")]), None);
    }
}
