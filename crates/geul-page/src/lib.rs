//! Pages as pictures: the rhwp engine lays the document out and draws SVG, resvg turns it into a
//! PNG. Reads bytes and returns bytes; the only thing it takes from the computer are its fonts.
use resvg::{tiny_skia, usvg};
use rhwp::document_core::DocumentCore;
use std::sync::{Arc, OnceLock};

pub struct Pages(DocumentCore);

impl Pages {
    pub fn open(bytes: &[u8]) -> Result<Pages, String> {
        DocumentCore::from_bytes(bytes).map(Pages).map_err(|e| e.to_string())
    }

    pub fn count(&self) -> usize {
        self.0.page_count() as usize
    }

    /// Page `n` (from 0) as PNG, its longer side `side` pixels.
    pub fn png(&self, n: usize, side: u32) -> Result<Vec<u8>, String> {
        let svg = self.0.render_page_svg_native(n as u32).map_err(|e| e.to_string())?;
        let mut options = usvg::Options { fontdb: fonts(), ..Default::default() };
        // A document may name a file or an address as a picture: never open one.
        options.image_href_resolver.resolve_string = Box::new(|_, _| None);
        let tree = usvg::Tree::from_str(&svg, &options).map_err(|e| e.to_string())?;
        let (w, h) = (tree.size().width(), tree.size().height());
        let scale = side.clamp(200, 4000) as f32 / w.max(h).max(1.0);
        let mut page = tiny_skia::Pixmap::new((w * scale).ceil().max(1.0) as u32, (h * scale).ceil().max(1.0) as u32).ok_or("the page has no size")?;
        page.fill(tiny_skia::Color::WHITE);
        resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut page.as_mut());
        page.encode_png().map_err(|e| e.to_string())
    }
}

fn fonts() -> Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            for f in ["Apple SD Gothic Neo", "Noto Sans CJK KR", "Noto Sans KR", "Malgun Gothic", "NanumGothic"] {
                if db.faces().any(|x| x.families.iter().any(|n| n.0 == f)) {
                    db.set_sans_serif_family(f);
                    db.set_serif_family(f);
                    break;
                }
            }
            Arc::new(db)
        })
        .clone()
}
