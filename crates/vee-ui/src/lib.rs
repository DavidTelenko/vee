pub mod icons;
pub mod lualine;
pub mod surface;
pub mod theme;
pub mod viewport;

pub use icons::{
    DEFAULT_FILE_ICON, DIR_COLOR, DIRECTORY_ICON, DevIcon, GIT_ICON, SYMLINK_ICON,
    diagnostic_sign_icon,
};
pub use lualine::LualineOptions;
pub use surface::{
    BorderStyle, Cell, ImagePlaceholderCell, KITTY_DIACRITICS, KITTY_PLACEHOLDER_CHAR, Surface,
};
pub use theme::{Style, Theme};
pub use viewport::{
    CmdSuggestion, CompletionKind, CompletionOverlayItem, DEFAULT_DOCUMENT_COLOR_SYMBOL,
    DocumentColorOptions, DocumentColorStyle, FALLBACK_DOCUMENT_COLOR_SYMBOL, FinderLayout,
    FinderResultItem, GrappleItem, GrepResultInfo, HopHint, IndentGuidesOptions, IndentScope,
    LinkedHeaderRow, LinkedViewportData, ListCharsOptions, NotificationLevel, NotificationToast,
    Overlay, PreviewPosition, PromptPosition, QuickfixGutterRow, QuickfixViewportData, Rect,
    ResultsOrder, SubstitutePreview, ViewportOptions, VirtualTextOptions, VirtualTextSource,
    WhichKeyItem, WhichKeyPopup, WhichKeyPreset, cursor_popup_rect, detect_indent_scope,
    finder_preview_inner_rect, render_buffer, render_buffer_in_rect, render_cmdline_suggestions,
    render_cursor_popup, render_notifications, render_overlay, render_split_separator,
    render_statusline_and_cmdline, render_which_key,
};
