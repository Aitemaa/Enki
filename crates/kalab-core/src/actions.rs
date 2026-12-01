//! Keyboard shortcut reference table shared by input dispatch and the `?` overlay.

/// Static shortcut row displayed in the `?` shortcuts overlay.
#[derive(Debug, Clone, Copy)]
pub struct ShortcutHelp {
    pub keys: &'static str,
    pub description: &'static str,
}

pub const SHORTCUTS: &[ShortcutHelp] = &[
    ShortcutHelp {
        keys: "Ctrl+O",
        description: "Open image",
    },
    ShortcutHelp {
        keys: "Ctrl+Shift+E",
        description: "Export image",
    },
    ShortcutHelp {
        keys: "Ctrl+Z / Shift+Z",
        description: "Undo / Redo",
    },
    ShortcutHelp {
        keys: "\\",
        description: "Toggle Before / After",
    },
    ShortcutHelp {
        keys: "Y",
        description: "Split-screen Before / After",
    },
    ShortcutHelp {
        keys: "J",
        description: "Shadow / Highlight clipping",
    },
    ShortcutHelp {
        keys: "C",
        description: "Crop & Straighten tool",
    },
    ShortcutHelp {
        keys: "L",
        description: "3D .cube LUT panel",
    },
    ShortcutHelp {
        keys: "Z / Ctrl+0",
        description: "Toggle 100% / Fit canvas",
    },
    ShortcutHelp {
        keys: "Scroll / Space+Drag",
        description: "Zoom / Pan canvas",
    },
    ShortcutHelp {
        keys: "Ctrl+Shift+C / V",
        description: "Copy / Paste edit settings",
    },
    ShortcutHelp {
        keys: "Tab / F",
        description: "Toggle Inspector / Filmstrip",
    },
    ShortcutHelp {
        keys: "1–5 / P / X / U",
        description: "Rate / Pick / Reject / Unflag",
    },
    ShortcutHelp {
        keys: "Left / Right",
        description: "Previous / Next photo",
    },
    ShortcutHelp {
        keys: "Shift+R",
        description: "Reset all edits",
    },
    ShortcutHelp {
        keys: "?",
        description: "Keyboard shortcuts",
    },
    ShortcutHelp {
        keys: "Esc / Ctrl+W",
        description: "Close overlay / Quit",
    },
];
