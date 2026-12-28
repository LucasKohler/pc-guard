use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

fn default_close_timeout() -> u64 {
    15
}

fn default_login_sweep() -> u64 {
    180
}

fn default_openbot_wait() -> u64 {
    30
}

fn default_parsec_poll() -> u64 {
    3
}

fn default_parsec_grace() -> u64 {
    15
}

fn default_mic_interval() -> u64 {
    250
}

fn default_mic_key() -> String {
    "F15".to_string()
}

fn default_monitor() -> String {
    r"\\.\DISPLAY1".to_string()
}

fn default_fabrica_id() -> String {
    "8310b911-733f-46f6-916f-578886870cf3".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DisplayModeConfig {
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
}

impl DisplayModeConfig {
    pub fn is_blank(&self) -> bool {
        self.width == 0 || self.height == 0 || self.refresh_hz == 0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HindsightConfig {
    #[serde(default)]
    pub compose: String,
    #[serde(default = "default_hindsight_health")]
    pub health: String,
}

fn default_hindsight_health() -> String {
    "http://127.0.0.1:8888/health".to_string()
}

impl Default for HindsightConfig {
    fn default() -> Self {
        Self {
            compose: r"C:\Users\lucas\infra-agentes\hindsight\docker-compose.yml".to_string(),
            health: default_hindsight_health(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OpenBotConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub cli: String,
    #[serde(default)]
    pub agent: String,
    #[serde(default)]
    pub task: String,
    #[serde(default = "default_openbot_wait")]
    pub wait_secs: u64,
}

impl Default for OpenBotConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            cli: r"C:\Users\lucas\AppData\Local\Programs\OpenBot\resources\cli\openbot-cli.mjs"
                .to_string(),
            agent: "Chief of Staff".to_string(),
            task: "O Lucas ativou o modo jogo: não vai ter mais trabalho agora. Peça a todos os agentes que fechem todas as abas e janelas de navegador que estiverem abertas (Chrome, Brave, navegador do OpenBot, agent-browser) e encerrem as sessões de navegador. Não comece nenhuma tarefa nova.".to_string(),
            wait_secs: default_openbot_wait(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum PieceKind {
    App,
    Docker,
    Task,
    Schedule,
    WindowsGameMode,
}

impl Default for PieceKind {
    fn default() -> Self {
        Self::App
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PieceConfig {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub kind: PieceKind,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub relaunch: bool,
    #[serde(default)]
    pub launch_always: bool,
    #[serde(default)]
    pub launch_only: bool,
    #[serde(default)]
    pub close_last: bool,
    #[serde(default)]
    pub processes: Vec<String>,
    #[serde(default)]
    pub path_contains: Vec<String>,
    #[serde(default)]
    pub path_except: Vec<String>,
    #[serde(default)]
    pub command_line: Option<String>,
    #[serde(default)]
    pub aumid: Option<String>,
    #[serde(default)]
    pub exe: Option<String>,
    #[serde(default)]
    pub task: Option<String>,
}

impl PieceConfig {
    pub fn display_name(&self) -> &str {
        if self.name.trim().is_empty() {
            &self.id
        } else {
            &self.name
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModesConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub login_mode: Option<String>,
    #[serde(default = "default_close_timeout")]
    pub close_timeout_secs: u64,
    #[serde(default = "default_login_sweep")]
    pub login_sweep_secs: u64,
    #[serde(default)]
    pub preserve_children_of: Vec<String>,
    #[serde(default)]
    pub hindsight: HindsightConfig,
    #[serde(default)]
    pub openbot: OpenBotConfig,
    #[serde(default = "default_fabrica_id")]
    pub fabrica_automation_id: String,
    #[serde(default)]
    pub pieces: Vec<PieceConfig>,
}

impl Default for ModesConfig {
    fn default() -> Self {
        Self::kohler_defaults()
    }
}

impl ModesConfig {
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            login_mode: None,
            close_timeout_secs: default_close_timeout(),
            login_sweep_secs: default_login_sweep(),
            preserve_children_of: Vec::new(),
            hindsight: HindsightConfig::default(),
            openbot: OpenBotConfig {
                enabled: false,
                ..OpenBotConfig::default()
            },
            fabrica_automation_id: default_fabrica_id(),
            pieces: Vec::new(),
        }
    }

    pub fn kohler_defaults() -> Self {
        Self {
            enabled: true,
            login_mode: Some("jogo".to_string()),
            close_timeout_secs: 15,
            login_sweep_secs: 180,
            preserve_children_of: vec!["openbot".to_string(), "claude".to_string()],
            hindsight: HindsightConfig::default(),
            openbot: OpenBotConfig::default(),
            fabrica_automation_id: default_fabrica_id(),
            pieces: kohler_pieces(),
        }
    }

    pub fn enabled_pieces(&self) -> impl Iterator<Item = &PieceConfig> {
        self.pieces.iter().filter(|piece| piece.enabled)
    }

    pub fn piece(&self, id: &str) -> Option<&PieceConfig> {
        self.pieces.iter().find(|piece| piece.id == id)
    }
}

fn piece_app(
    id: &str,
    name: &str,
    relaunch: bool,
    processes: &[&str],
    path_contains: &[&str],
    aumid: Option<&str>,
    exe: Option<&str>,
) -> PieceConfig {
    PieceConfig {
        id: id.to_string(),
        name: name.to_string(),
        kind: PieceKind::App,
        enabled: true,
        relaunch,
        launch_always: false,
        launch_only: false,
        close_last: false,
        processes: processes.iter().map(|value| (*value).to_string()).collect(),
        path_contains: path_contains
            .iter()
            .map(|value| (*value).to_string())
            .collect(),
        path_except: Vec::new(),
        command_line: None,
        aumid: aumid.map(str::to_string),
        exe: exe.map(str::to_string),
        task: None,
    }
}

fn kohler_pieces() -> Vec<PieceConfig> {
    let pieces = vec![
        piece_app(
            "orca",
            "Orca",
            true,
            &["Orca"],
            &[],
            Some("com.stablyai.orca"),
            None,
        ),
        {
            let mut piece = piece_app(
                "openbot",
                "OpenBot (fecha por último)",
                true,
                &["OpenBot"],
                &[r"\OpenBot\provider-runtimes\"],
                Some("app.openbot.desktop"),
                None,
            );
            piece.launch_always = true;
            piece.close_last = true;
            piece
        },
        {
            let mut piece = piece_app(
                "tailscale",
                "Tailscale (ícone; o serviço fica)",
                true,
                &["tailscale-ipn"],
                &[],
                None,
                Some(r"C:\Program Files\Tailscale\tailscale-ipn.exe"),
            );
            piece.launch_always = true;
            piece
        },
        piece_app(
            "codex",
            "Codex (app)",
            true,
            &[],
            &[
                r"\WindowsApps\OpenAI.Codex_",
                r"\AppData\Local\OpenAI\Codex\",
                r"\.cache\codex-runtimes\",
            ],
            Some("OpenAI.Codex_2p2nqsd0c76g0!App"),
            None,
        ),
        piece_app(
            "opencode",
            "OpenCode Desktop (servidor)",
            false,
            &[],
            &[r"\ai.opencode.desktop\"],
            Some("ai.opencode.desktop"),
            None,
        ),
        {
            let mut piece = piece_app(
                "codex-cli",
                "Codex CLI (soltos)",
                false,
                &[],
                &[r"\AppData\Local\Programs\OpenAI\Codex\", r"\.codex\"],
                None,
                None,
            );
            piece.path_except = vec![r"\extension-host\".to_string()];
            piece
        },
        piece_app(
            "opencode-cli",
            "OpenCode CLI (workers)",
            false,
            &[],
            &[
                r"\npm\node_modules\@opencode\",
                r"\npm\node_modules\opencode-ai\",
            ],
            None,
            None,
        ),
        piece_app(
            "antigravity",
            "Antigravity (agy)",
            true,
            &[],
            &[r"\AppData\Local\Programs\antigravity\"],
            Some("electron.app.Antigravity"),
            None,
        ),
        piece_app(
            "gemini",
            "Gemini (app)",
            true,
            &[],
            &[r"\AppData\Local\Google\Gemini\"],
            Some("com.google.gemini.windows"),
            None,
        ),
        piece_app(
            "cursor",
            "Cursor",
            true,
            &[],
            &[r"\AppData\Local\Programs\cursor\"],
            Some("Anysphere.Cursor"),
            None,
        ),
        piece_app(
            "grok",
            "Grok Bot",
            true,
            &[],
            &[r"\AppData\Local\Programs\Grok Bot\"],
            Some("electron.app.Grok Bot"),
            None,
        ),
        piece_app(
            "ollama",
            "Ollama",
            true,
            &["ollama app", "ollama"],
            &[],
            None,
            Some(r"C:\Users\lucas\AppData\Local\Programs\Ollama\ollama app.exe"),
        ),
        piece_app(
            "t3",
            "T3 Code",
            true,
            &["T3 Code (Beta)"],
            &[],
            Some("com.t3tools.t3code"),
            None,
        ),
        piece_app(
            "obsidian",
            "Obsidian",
            true,
            &["Obsidian"],
            &[],
            Some("md.obsidian"),
            None,
        ),
        PieceConfig {
            id: "docker".to_string(),
            name: "Docker + Hindsight + WSL".to_string(),
            kind: PieceKind::Docker,
            enabled: true,
            relaunch: false,
            launch_always: false,
            launch_only: false,
            close_last: false,
            processes: vec![
                "vmmemWSL".to_string(),
                "vmmem".to_string(),
                "Docker Desktop".to_string(),
                "com.docker.backend".to_string(),
                "com.docker.build".to_string(),
            ],
            path_contains: Vec::new(),
            path_except: Vec::new(),
            command_line: None,
            aumid: None,
            exe: None,
            task: None,
        },
        PieceConfig {
            id: "qmd".to_string(),
            name: "QMD (busca)".to_string(),
            kind: PieceKind::Task,
            enabled: true,
            relaunch: false,
            launch_always: false,
            launch_only: false,
            close_last: false,
            processes: Vec::new(),
            path_contains: Vec::new(),
            path_except: Vec::new(),
            command_line: Some("*qmd*mcp --http*".to_string()),
            aumid: None,
            exe: None,
            task: Some("QMD MCP HTTP".to_string()),
        },
        PieceConfig {
            id: "1mcp".to_string(),
            name: "1MCP (gateway)".to_string(),
            kind: PieceKind::Task,
            enabled: true,
            relaunch: false,
            launch_always: false,
            launch_only: false,
            close_last: false,
            processes: Vec::new(),
            path_contains: Vec::new(),
            path_except: Vec::new(),
            command_line: Some("*1mcp*serve*".to_string()),
            aumid: None,
            exe: None,
            task: Some("1MCP gateway".to_string()),
        },
        PieceConfig {
            id: "consolidacao".to_string(),
            name: "Consolidação das 23h".to_string(),
            kind: PieceKind::Schedule,
            enabled: true,
            relaunch: false,
            launch_always: false,
            launch_only: false,
            close_last: false,
            processes: Vec::new(),
            path_contains: Vec::new(),
            path_except: Vec::new(),
            command_line: None,
            aumid: None,
            exe: None,
            task: Some("Hindsight consolidacao diaria".to_string()),
        },
        PieceConfig {
            id: "modo-windows".to_string(),
            name: "Modo de Jogo do Windows".to_string(),
            kind: PieceKind::WindowsGameMode,
            enabled: true,
            relaunch: false,
            launch_always: false,
            launch_only: false,
            close_last: false,
            processes: Vec::new(),
            path_contains: Vec::new(),
            path_except: Vec::new(),
            command_line: None,
            aumid: None,
            exe: None,
            task: None,
        },
        {
            let mut piece = piece_app(
                "claude",
                "Claude (app)",
                true,
                &[],
                &[r"\WindowsApps\Claude_"],
                Some("Claude_pzs8sxrjxfjjc!Claude"),
                None,
            );
            piece.enabled = false;
            piece
        },
        {
            let mut piece = piece_app(
                "chrome",
                "Chrome (extra)",
                true,
                &["chrome"],
                &[],
                None,
                Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
            );
            piece.enabled = false;
            piece
        },
        {
            let mut piece = piece_app(
                "brave",
                "Brave (extra)",
                true,
                &["brave"],
                &[],
                None,
                Some(r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe"),
            );
            piece.enabled = false;
            piece
        },
        {
            let mut piece = piece_app(
                "vscode",
                "VS Code (extra)",
                true,
                &["Code"],
                &[],
                None,
                Some(r"C:\Users\lucas\AppData\Local\Programs\Microsoft VS Code\Code.exe"),
            );
            piece.enabled = false;
            piece
        },
    ];
    pieces
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ParsecConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_monitor")]
    pub monitor: String,
    #[serde(default = "default_parsec_mode")]
    pub mode: DisplayModeConfig,
    #[serde(default = "default_normal_mode")]
    pub fallback: DisplayModeConfig,
    #[serde(default = "default_parsec_poll")]
    pub poll_interval_secs: u64,
    #[serde(default = "default_parsec_grace")]
    pub disconnect_grace_secs: u64,
    #[serde(default)]
    pub log_path: Option<String>,
}

fn default_parsec_mode() -> DisplayModeConfig {
    DisplayModeConfig {
        width: 1920,
        height: 1080,
        refresh_hz: 60,
    }
}

fn default_normal_mode() -> DisplayModeConfig {
    DisplayModeConfig {
        width: 2560,
        height: 1440,
        refresh_hz: 165,
    }
}

impl Default for ParsecConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            monitor: default_monitor(),
            mode: default_parsec_mode(),
            fallback: default_normal_mode(),
            poll_interval_secs: default_parsec_poll(),
            disconnect_grace_secs: default_parsec_grace(),
            log_path: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscordMuteApp {
    pub name: String,
    pub pattern: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscordMuteConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_mic_key")]
    pub key: String,
    #[serde(default = "default_mic_interval")]
    pub poll_interval_ms: u64,
    #[serde(default = "default_mute_apps")]
    pub apps: Vec<DiscordMuteApp>,
}

fn default_mute_apps() -> Vec<DiscordMuteApp> {
    vec![
        DiscordMuteApp {
            name: "Orca".to_string(),
            pattern: r"(?i)#Programs#orca#Orca\.exe$".to_string(),
        },
        DiscordMuteApp {
            name: "Claude".to_string(),
            pattern: r"(?i)^Claude_pzs8sxrjxfjjc$".to_string(),
        },
        DiscordMuteApp {
            name: "Codex".to_string(),
            pattern: r"(?i)^OpenAI\.Codex_".to_string(),
        },
        DiscordMuteApp {
            name: "Gemini".to_string(),
            pattern: r"(?i)#Google#Gemini#app-[^#]+#Gemini\.exe$".to_string(),
        },
        DiscordMuteApp {
            name: "Antigravity".to_string(),
            pattern: r"(?i)#Programs#antigravity#Antigravity\.exe$".to_string(),
        },
        DiscordMuteApp {
            name: "T3 Code".to_string(),
            pattern: r"(?i)#Programs#t3code#T3 Code \(Beta\)\.exe$".to_string(),
        },
        DiscordMuteApp {
            name: "OpenBot".to_string(),
            pattern: r"(?i)#Programs#OpenBot#OpenBot\.exe$".to_string(),
        },
    ]
}

impl Default for DiscordMuteConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            key: default_mic_key(),
            poll_interval_ms: default_mic_interval(),
            apps: default_mute_apps(),
        }
    }
}
