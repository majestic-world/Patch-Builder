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
                canvas: rgb(0x15181d),
                panel: rgb(0x1d2229),
                raised: rgb(0x242b34),
                hover: rgb(0x2b3541),
                selected: rgb(0x2b4052),
                border: rgb(0x343d48),
                control_border: rgb(0x667586),
                text: rgb(0xedf1f5),
                muted: rgb(0xa8b6c6),
                accent: rgb(0x93bdde),
                accent_hover: rgb(0xb4d4ed),
                accent_ink: rgb(0x162432),
                new: rgb(0x8fcbab),
                changed: rgb(0xe7be84),
                danger: rgb(0xf2a29a),
            }
        } else {
            Self {
                canvas: rgb(0xeef2f6),
                panel: rgb(0xfbfcfe),
                raised: rgb(0xe9eff5),
                hover: rgb(0xe0e8f1),
                selected: rgb(0xd5e7f5),
                border: rgb(0xcbd5df),
                control_border: rgb(0x748698),
                text: rgb(0x202e3b),
                muted: rgb(0x4d6073),
                accent: rgb(0x255e87),
                accent_hover: rgb(0x184a70),
                accent_ink: rgb(0xffffff),
                new: rgb(0x246747),
                changed: rgb(0x855313),
                danger: rgb(0xa22928),
            }
        }
    }
}
