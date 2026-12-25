//! Keyboard shortcut reference table shared by input dispatch and the `?` overlay.

/// Static shortcut row displayed in the `?` shortcuts overlay.
#[derive(Debug, Clone, Copy)]
pub struct ShortcutHelp {
    pub keys: &'static str,
    pub description: &'static str,
}

pub const SHORTCUTS: &[ShortcutHelp] = &[
    ShortcutHelp {
        keys: "Ctrl+O / O",
        description: "Open photo",
    },
    ShortcutHelp {
        keys: "Ctrl+Shift+O",
        description: "Open folder",
    },
    ShortcutHelp {
        keys: "Ctrl+Shift+E",
        description: "Export",
    },
    ShortcutHelp {
        keys: "Ctrl+Z",
        description: "Undo",
    },
    ShortcutHelp {
        keys: "Ctrl+Shift+Z",
        description: "Redo",
    },
    ShortcutHelp {
        keys: "Shift+R",
        description: "Reset all edits",
    },
    ShortcutHelp {
        keys: "Ctrl+Shift+C / V",
        description: "Copy / paste edits",
    },
    ShortcutHelp {
        keys: "\\",
        description: "Hold or tap for the original",
    },
    ShortcutHelp {
        keys: "Y",
        description: "Split before / after",
    },
    ShortcutHelp {
        keys: "J",
        description: "Clipping warning",
    },
    ShortcutHelp {
        keys: "Z",
        description: "Fit / 100%",
    },
    ShortcutHelp {
        keys: "Ctrl+0 / Ctrl+1",
        description: "Fit / 100%",
    },
    ShortcutHelp {
        keys: "Ctrl + / Ctrl -",
        description: "Zoom in / out",
    },
    ShortcutHelp {
        keys: "Space + drag",
        description: "Pan",
    },
    ShortcutHelp {
        keys: "B",
        description: "Canvas background",
    },
    ShortcutHelp {
        keys: "C",
        description: "Crop and straighten",
    },
    ShortcutHelp {
        keys: "Enter / Esc",
        description: "Apply / cancel crop",
    },
    ShortcutHelp {
        keys: "M",
        description: "Masking",
    },
    ShortcutHelp {
        keys: "O / Shift+O",
        description: "Mask overlay / mask only",
    },
    ShortcutHelp {
        keys: "H",
        description: "Healing",
    },
    ShortcutHelp {
        keys: "[ / ]",
        description: "Brush size",
    },
    ShortcutHelp {
        keys: "Shift+[ / ]",
        description: "Brush feather",
    },
    ShortcutHelp {
        keys: "Delete",
        description: "Remove mask, spot, or curve point",
    },
    ShortcutHelp {
        keys: "W",
        description: "White balance picker",
    },
    ShortcutHelp {
        keys: "L",
        description: "LUT panel",
    },
    ShortcutHelp {
        keys: "Left / Right",
        description: "Previous / next photo",
    },
    ShortcutHelp {
        keys: "1 to 5 / 0",
        description: "Star rating / clear",
    },
    ShortcutHelp {
        keys: "P / X / U",
        description: "Pick / reject / unflag",
    },
    ShortcutHelp {
        keys: "F",
        description: "Filmstrip",
    },
    ShortcutHelp {
        keys: "Tab",
        description: "Inspector",
    },
    ShortcutHelp {
        keys: "?",
        description: "This list",
    },
    ShortcutHelp {
        keys: "Esc / Ctrl+W",
        description: "Close tool / close window",
    },
];
