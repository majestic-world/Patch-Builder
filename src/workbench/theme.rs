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
                canvas: rgb(0x111217),
                panel: rgb(0x191a21),
                raised: rgb(0x202129),
                hover: rgb(0x2b2c37),
                selected: rgb(0x302c48),
                border: rgb(0x30313b),
                control_border: rgb(0x40414e),
                text: rgb(0xf2f2f7),
                muted: rgb(0xabaeba),
                disabled: rgb(0x858694),
                accent: rgb(0xada1ff),
                accent_hover: rgb(0xc2b9ff),
                accent_ink: rgb(0x1b1538),
                new: rgb(0x65d9b0),
                changed: rgb(0xf4bb72),
                danger: rgb(0xff8e96),
            }
        } else {
            Self {
                canvas: rgb(0xf4f5f9),
                panel: rgb(0xffffff),
                raised: rgb(0xf7f7fb),
                hover: rgb(0xeeeef6),
                selected: rgb(0xebe8ff),
                border: rgb(0xdddfe9),
                control_border: rgb(0xc8cad8),
                text: rgb(0x202132),
                muted: rgb(0x5d6075),
                disabled: rgb(0x76798c),
                accent: rgb(0x6051cf),
                accent_hover: rgb(0x4b3bb8),
                accent_ink: rgb(0xffffff),
                new: rgb(0x067653),
                changed: rgb(0x995300),
                danger: rgb(0xbe3349),
            }
        }
    }
}
