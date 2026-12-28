use std::collections::{HashMap, HashSet, VecDeque};

use pc_guard_core::modes::{ModesConfig, PieceConfig};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessSnapshot {
    pub pid: u32,
    pub parent_pid: u32,
    pub name: String,
    pub path: Option<String>,
    pub command_line: Option<String>,
}

pub fn file_stem(name: &str) -> &str {
    name.strip_suffix(".exe")
        .or_else(|| name.strip_suffix(".EXE"))
        .unwrap_or(name)
}

pub fn glob_match(pattern: &str, text: &str) -> bool {
    glob_match_inner(pattern.as_bytes(), text.as_bytes())
}

fn glob_match_inner(pattern: &[u8], text: &[u8]) -> bool {
    let mut pattern_idx = 0;
    let mut text_idx = 0;
    let mut star_pattern = None;
    let mut star_text = 0;

    while text_idx < text.len() {
        if pattern_idx < pattern.len()
            && (pattern[pattern_idx] == b'?'
                || pattern[pattern_idx].eq_ignore_ascii_case(&text[text_idx]))
        {
            pattern_idx += 1;
            text_idx += 1;
            continue;
        }
        if pattern_idx < pattern.len() && pattern[pattern_idx] == b'*' {
            star_pattern = Some(pattern_idx);
            star_text = text_idx;
            pattern_idx += 1;
            continue;
        }
        if let Some(star) = star_pattern {
            pattern_idx = star + 1;
            star_text += 1;
            text_idx = star_text;
            continue;
        }
        return false;
    }

    while pattern_idx < pattern.len() && pattern[pattern_idx] == b'*' {
        pattern_idx += 1;
    }
    pattern_idx == pattern.len()
}

fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    haystack
        .to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

pub fn piece_matches(piece: &PieceConfig, process: &ProcessSnapshot) -> bool {
    if let Some(path) = process.path.as_deref() {
        if piece
            .path_except
            .iter()
            .any(|except| !except.is_empty() && contains_ignore_case(path, except))
        {
            return false;
        }
    }

    let stem = file_stem(&process.name);
    if piece
        .processes
        .iter()
        .any(|name| !name.is_empty() && stem.eq_ignore_ascii_case(name))
    {
        return true;
    }

    if let Some(path) = process.path.as_deref() {
        if piece
            .path_contains
            .iter()
            .any(|part| !part.is_empty() && contains_ignore_case(path, part))
        {
            return true;
        }
    }

    if let (Some(pattern), Some(command_line)) =
        (piece.command_line.as_deref(), process.command_line.as_deref())
    {
        if !pattern.is_empty() && glob_match(pattern, command_line) {
            return true;
        }
    }

    false
}

pub fn matching_pids(piece: &PieceConfig, processes: &[ProcessSnapshot]) -> Vec<u32> {
    let mut ids: Vec<u32> = processes
        .iter()
        .filter(|process| piece_matches(piece, process))
        .map(|process| process.pid)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn children_map(processes: &[ProcessSnapshot]) -> HashMap<u32, Vec<u32>> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for process in processes {
        children
            .entry(process.parent_pid)
            .or_default()
            .push(process.pid);
    }
    children
}

pub fn descendants(roots: &[u32], processes: &[ProcessSnapshot]) -> Vec<u32> {
    let children = children_map(processes);
    let mut seen: HashSet<u32> = roots.iter().copied().collect();
    let mut queue: VecDeque<u32> = roots.iter().copied().collect();
    let mut out = Vec::new();
    while let Some(current) = queue.pop_front() {
        if let Some(kids) = children.get(&current) {
            for child in kids {
                if seen.insert(*child) {
                    queue.push_back(*child);
                    out.push(*child);
                }
            }
        }
    }
    out.sort_unstable();
    out
}

pub fn preserved_pids(config: &ModesConfig, processes: &[ProcessSnapshot]) -> HashSet<u32> {
    let mut roots = Vec::new();
    for id in &config.preserve_children_of {
        if let Some(piece) = config.piece(id) {
            roots.extend(matching_pids(piece, processes));
        }
    }
    let mut preserved: HashSet<u32> = roots.iter().copied().collect();
    for pid in descendants(&roots, processes) {
        preserved.insert(pid);
    }
    preserved
}

pub fn piece_pids_excluding_preserved(
    piece: &PieceConfig,
    config: &ModesConfig,
    processes: &[ProcessSnapshot],
    self_pid: u32,
) -> Vec<u32> {
    let preserve_self = config
        .preserve_children_of
        .iter()
        .any(|id| id == &piece.id);
    let preserved = if preserve_self {
        HashSet::new()
    } else {
        preserved_pids(config, processes)
    };
    matching_pids(piece, processes)
        .into_iter()
        .filter(|pid| *pid != self_pid && !preserved.contains(pid))
        .collect()
}
