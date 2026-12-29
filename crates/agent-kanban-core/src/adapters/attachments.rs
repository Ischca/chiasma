//! Image attachments shared by every launch path (Direct, Orchestrator, Goal, Subagent).
//!
//! Codex (`-i` / `localImage`) and Antigravity ACP (base64 content blocks) receive images natively,
//! but Claude Code `-p` and the non-ACP Antigravity CLI have no image input. Every turn therefore
//! also lists the saved file paths in its prompt so each provider can open the image itself.

use std::path::{Path, PathBuf};

/// Upper bound on images forwarded to one turn; the most recent attachments win.
pub const MAX_TURN_IMAGES: usize = 6;

const ATTACHMENTS_MARKER: &str = "/.chiasma/attachments/";

pub fn is_supported_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "gif"
            )
        })
}

fn canonical(path: &str) -> Option<PathBuf> {
    std::fs::canonicalize(path).ok()
}

fn is_allowed_location(path: &str, allowed_roots: &[&str]) -> bool {
    let Some(resolved) = canonical(path) else {
        return false;
    };
    resolved.to_string_lossy().contains(ATTACHMENTS_MARKER)
        || allowed_roots
            .iter()
            .filter(|root| !root.trim().is_empty())
            .filter_map(|root| canonical(root.trim()))
            .any(|root| resolved.starts_with(root))
}

/// Keeps the image files a turn may hand to an agent: existing image files saved under
/// `.chiasma/attachments/` or inside one of `allowed_roots` (worktree / repository).
/// Duplicates are dropped and at most [`MAX_TURN_IMAGES`] of the most recent paths are kept.
pub fn sanitize_turn_image_paths(image_paths: &[String], allowed_roots: &[&str]) -> Vec<String> {
    let mut valid: Vec<String> = Vec::new();
    for raw in image_paths {
        let path = raw.trim();
        let acceptable = !path.is_empty()
            && !path.contains('\0')
            && Path::new(path).is_file()
            && is_supported_image_path(Path::new(path))
            && is_allowed_location(path, allowed_roots);
        if acceptable && !valid.iter().any(|existing| existing == path) {
            valid.push(path.to_string());
        }
    }
    let overflow = valid.len().saturating_sub(MAX_TURN_IMAGES);
    valid.split_off(overflow)
}

/// Prompt section listing attached image paths, appended to every provider's turn prompt.
pub fn image_prompt_section(image_paths: &[String]) -> String {
    if image_paths.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = image_paths.iter().map(|path| format!("- {path}")).collect();
    format!(
        "\n\n## Attached Screenshots / Images\nThe user attached these image files. If an image is not already shown to you, open the file (for example with your file Read tool) before answering.\n{}",
        lines.join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("chiasma-attach-{name}-{nanos}"));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn keeps_existing_images_under_attachments_or_allowed_roots_only() {
        let root = temp_dir("sanitize");
        let attachments = root.join("elsewhere/.chiasma/attachments");
        fs::create_dir_all(&attachments).expect("attachments dir");
        let worktree = root.join("wt");
        fs::create_dir_all(&worktree).expect("worktree dir");
        let outside = root.join("outside");
        fs::create_dir_all(&outside).expect("outside dir");
        let saved = attachments.join("clipboard.png");
        let in_tree = worktree.join("shot.JPG");
        let stray = outside.join("stray.png");
        let not_image = worktree.join("secret.env");
        for file in [&saved, &in_tree, &stray, &not_image] {
            fs::write(file, b"x").expect("write file");
        }
        let input: Vec<String> = [
            saved.to_string_lossy().to_string(),
            format!("  {}  ", in_tree.to_string_lossy()),
            stray.to_string_lossy().to_string(),
            not_image.to_string_lossy().to_string(),
            worktree.join("missing.png").to_string_lossy().to_string(),
            format!("{}/../outside/stray.png", worktree.to_string_lossy()),
            saved.to_string_lossy().to_string(),
        ]
        .to_vec();
        let kept = sanitize_turn_image_paths(&input, &[worktree.to_str().unwrap_or_default()]);
        assert_eq!(
            kept,
            vec![
                saved.to_string_lossy().to_string(),
                in_tree.to_string_lossy().to_string()
            ]
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn keeps_the_most_recent_images_when_over_the_limit() {
        let root = temp_dir("limit");
        let paths: Vec<String> = (0..MAX_TURN_IMAGES + 2)
            .map(|i| {
                let path = root.join(format!("img-{i}.png"));
                fs::write(&path, b"x").expect("write image");
                path.to_string_lossy().to_string()
            })
            .collect();
        let kept = sanitize_turn_image_paths(&paths, &[root.to_str().unwrap_or_default()]);
        assert_eq!(kept, paths[2..].to_vec());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn prompt_section_lists_each_path_and_is_empty_without_images() {
        assert!(image_prompt_section(&[]).is_empty());
        let section = image_prompt_section(&["/tmp/a.png".to_string(), "/tmp/b.png".to_string()]);
        assert!(section.contains("## Attached Screenshots / Images"));
        assert!(section.contains("- /tmp/a.png\n- /tmp/b.png"));
    }
}
