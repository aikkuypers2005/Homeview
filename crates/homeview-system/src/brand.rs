//! The Homeview logo, for the pages the display shows on a phone.

/// The logo as an SVG picture. Written by `scripts/make-logo.ps1`.
pub const LOGO_SVG: &str = include_str!("../../../assets/logo/homeview.svg");

/// The logo as an address a page can name as its icon: the picture itself, spelt so that
/// it can sit inside a quoted attribute.
pub fn logo_address() -> String {
    let mut address = String::from("data:image/svg+xml,");
    for c in LOGO_SVG.trim().chars() {
        match c {
            '\n' | '\r' => {}
            '%' => address.push_str("%25"),
            '#' => address.push_str("%23"),
            '<' => address.push_str("%3C"),
            '>' => address.push_str("%3E"),
            '"' => address.push_str("%22"),
            ' ' => address.push_str("%20"),
            c => address.push(c),
        }
    }
    address
}

/// What goes in a page's `<head>` so the browser shows the logo on its tab.
pub fn icon_link() -> String {
    format!("<link rel=\"icon\" href=\"{}\">", logo_address())
}

/// The top of a phone page: the logo beside the name.
pub fn page_header() -> String {
    format!(
        "<div style=\"display:flex;align-items:center;gap:10px;margin:0 0 22px\">\
         <span style=\"display:block;width:36px;height:36px\">{}</span>\
         <span style=\"font-size:17px;font-weight:600;color:#fff\">Homeview</span></div>",
        LOGO_SVG.trim()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_logo_is_a_picture_and_its_address_fits_inside_quotes() {
        assert!(LOGO_SVG.starts_with("<svg") && LOGO_SVG.trim_end().ends_with("</svg>"));
        // A house, a screen and its view on the icon shape.
        for part in [
            "viewBox=\"0 0 1024 1024\"",
            "hv-glow",
            "fill=\"#FFFFFF\"",
            "fill-rule=\"evenodd\"",
        ] {
            assert!(LOGO_SVG.contains(part), "{part}");
        }

        let address = logo_address();
        assert!(address.starts_with("data:image/svg+xml,%3Csvg"));
        assert!(!address.contains(['"', '<', '>', '#', '\n', ' ']));
        // Nothing was lost: undoing the spelling gives the picture back, line ends aside.
        let back = address["data:image/svg+xml,".len()..]
            .replace("%23", "#")
            .replace("%3C", "<")
            .replace("%3E", ">")
            .replace("%22", "\"")
            .replace("%20", " ")
            .replace("%25", "%");
        assert_eq!(back, LOGO_SVG.replace(['\n', '\r'], ""));

        assert!(icon_link().starts_with("<link rel=\"icon\" href=\"data:"));
        assert!(page_header().contains("<svg") && page_header().contains("Homeview"));
    }
}
