use regex::Regex;

use pc_guard_core::modes::DiscordMuteApp;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicAppMatch {
    pub name: String,
    pub key_name: String,
    pub packaged: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicKeyState {
    pub key_name: String,
    pub packaged: bool,
    pub last_start: Option<u64>,
    pub last_stop: Option<u64>,
}

pub fn match_mic_apps(apps: &[DiscordMuteApp], keys: &[(String, bool)]) -> Vec<MicAppMatch> {
    let compiled: Vec<(String, Regex)> = apps
        .iter()
        .filter_map(|app| {
            Regex::new(&app.pattern)
                .ok()
                .map(|regex| (app.name.clone(), regex))
        })
        .collect();
    let mut matches = Vec::new();
    for (key_name, packaged) in keys {
        for (name, regex) in &compiled {
            if regex.is_match(key_name) {
                matches.push(MicAppMatch {
                    name: name.clone(),
                    key_name: key_name.clone(),
                    packaged: *packaged,
                });
            }
        }
    }
    matches
}

pub fn packaged_open_token(key_name: &str) -> String {
    let family = key_name.split('_').next().unwrap_or(key_name);
    format!(r"\WindowsApps\{family}_")
}

pub fn unpackaged_open_token(key_name: &str) -> String {
    key_name.replace('#', r"\")
}

pub fn mic_in_use(state: &MicKeyState, boot_filetime: u64, app_open: bool) -> bool {
    let Some(start) = state.last_start.filter(|value| *value != 0) else {
        return false;
    };
    if state.last_stop.filter(|value| *value != 0).is_some() {
        return false;
    }
    if start < boot_filetime {
        return false;
    }
    app_open
}

pub fn evaluate_mic_usage(
    matches: &[MicAppMatch],
    states: &[MicKeyState],
    boot_filetime: u64,
    open_paths: &[String],
) -> Vec<String> {
    let mut names = Vec::new();
    for matched in matches {
        let Some(state) = states
            .iter()
            .find(|state| state.key_name == matched.key_name)
        else {
            continue;
        };
        let token = if matched.packaged {
            packaged_open_token(&matched.key_name)
        } else {
            unpackaged_open_token(&matched.key_name)
        };
        let app_open = open_paths.iter().any(|path| {
            path.to_ascii_lowercase()
                .contains(&token.to_ascii_lowercase())
        });
        if mic_in_use(state, boot_filetime, app_open)
            && !names.iter().any(|name| name == &matched.name)
        {
            names.push(matched.name.clone());
        }
    }
    names
}
