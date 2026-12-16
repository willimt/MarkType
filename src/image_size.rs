//! Optional Markdown image dimensions carried in the final part of the alt text.

pub(crate) const MAX_IMAGE_WIDTH: u32 = 12_000;

/// Accept `|640` and `|640x480`. Validate both dimensions but scale by width
/// alone so the displayed image keeps its original aspect ratio.
pub(crate) fn split_alt_size(alt: &str) -> (&str, Option<u32>) {
    fn positive_integer(s: &str) -> Option<u32> {
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse::<u32>().ok().filter(|&n| n > 0)
    }

    let Some((caption, size)) = alt.rsplit_once('|') else {
        return (alt, None);
    };
    let width = match size.split_once(['x', 'X']) {
        Some((width, height)) if positive_integer(height).is_some() => width,
        Some(_) => return (alt, None),
        None => size,
    };
    match positive_integer(width) {
        Some(w) if w <= MAX_IMAGE_WIDTH => (caption, Some(w)),
        _ => (alt, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_complete_dimension_suffix_is_removed() {
        for (alt, caption, width) in [
            ("|640", "", 640),
            ("图注|1", "图注", 1),
            ("a|b|640x480", "a|b", 640),
            ("图注|12000X8000", "图注", 12000),
        ] {
            assert_eq!(split_alt_size(alt), (caption, Some(width)));
        }
        for alt in [
            "640",
            "a|b",
            "|",
            "|0",
            "|-1",
            "|+1",
            "|12001",
            "|4294967296",
            "|x480",
            "|640x",
            "|640x0",
            "|640X-1",
            "|640x480x2",
            "|640px",
            "a| 640",
            "a|640 ",
        ] {
            assert_eq!(split_alt_size(alt), (alt, None), "{alt:?}");
        }
    }
}
