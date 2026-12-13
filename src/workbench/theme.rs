use gpui::{Rgba, rgb};

#[derive(Clone, Copy)]
pub(super) struct Theme {
    pub canvas: Rgba,
    pub panel: Rgba,
    pub raised: Rgba,
    pub hover: Rgba,
    pub selected: Rgba,
    pub border: Rgba,
    pub control_border: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub disabled: Rgba,
    pub accent: Rgba,
    pub accent_hover: Rgba,
    pub accent_ink: Rgba,
    pub new: Rgba,
    pub changed: Rgba,
    pub danger: Rgba,
}

impl Theme {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                canvas: rgb(0x25272a),
                panel: rgb(0x303235),
                raised: rgb(0x393c40),
                hover: rgb(0x45494e),
                selected: rgb(0x25526f),
                border: rgb(0x505459),
                control_border: rgb(0x666c73),
                text: rgb(0xf8f9fa),
                muted: rgb(0xcdd3da),
                disabled: rgb(0xabb5bf),
                accent: rgb(0x86c8ff),
                accent_hover: rgb(0xa8d8ff),
                accent_ink: rgb(0x0a2236),
                new: rgb(0x65d9b0),
                changed: rgb(0xf4bb72),
                danger: rgb(0xff8e96),
            }
        } else {
            Self {
                canvas: rgb(0xf3f5f6),
                panel: rgb(0xffffff),
                raised: rgb(0xf6f8f9),
                hover: rgb(0xeaf0f4),
                selected: rgb(0xdceefa),
                border: rgb(0xdbe1e5),
                control_border: rgb(0xc3cdd4),
                text: rgb(0x1a242c),
                muted: rgb(0x475867),
                disabled: rgb(0x65727d),
                accent: rgb(0x0964a8),
                accent_hover: rgb(0x07518b),
                accent_ink: rgb(0xffffff),
                new: rgb(0x067653),
                changed: rgb(0x995300),
                danger: rgb(0xbe3349),
            }
        }
    }
}
