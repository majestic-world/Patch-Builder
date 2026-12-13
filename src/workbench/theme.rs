use gpui::{Rgba, rgb};

#[derive(Clone, Copy)]
pub(super) struct Theme {
    pub canvas: Rgba,
    pub dots: Rgba,
    pub titlebar: Rgba,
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
    pub highlight: Rgba,
    pub new: Rgba,
    pub changed: Rgba,
    pub danger: Rgba,
}

impl Theme {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                canvas: rgb(0x2a2a2a),
                dots: rgb(0x434343),
                titlebar: rgb(0x2a2a2a),
                panel: rgb(0x171717),
                raised: rgb(0x222222),
                hover: rgb(0x333333),
                selected: rgb(0x434343),
                border: rgb(0x333333),
                control_border: rgb(0x434343),
                text: rgb(0xe6e6e6),
                muted: rgb(0xb3b3b3),
                disabled: rgb(0x939393),
                accent: rgb(0xd9d9d9),
                accent_hover: rgb(0xeeeeee),
                accent_ink: rgb(0x171717),
                highlight: rgb(0xf4cd88),
                new: rgb(0x82d99f),
                changed: rgb(0xf4cd88),
                danger: rgb(0xff8c80),
            }
        } else {
            Self {
                canvas: rgb(0xf3f5f6),
                dots: rgb(0xcdd3d8),
                titlebar: rgb(0xffffff),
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
                highlight: rgb(0x0964a8),
                new: rgb(0x067653),
                changed: rgb(0x995300),
                danger: rgb(0xbe3349),
            }
        }
    }
}
