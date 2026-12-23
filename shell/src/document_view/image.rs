use gtk::gdk::gdk_pixbuf;
use papers_document::DocumentAnnotations;
use papers_view::annotations_context::AddAnnotationData;

use super::*;
use cairo as cairo_rs;

// Images are shown as if they had 96 DPI, unless this makes them larger than
// this fraction of the page. They can be resized afterwards.
const POINTS_PER_PIXEL: f64 = 72.0 / 96.0;
const MAX_PAGE_FRACTION: f64 = 1.0 / 3.0;

// Poppler stores stamps uncompressed in memory and in the saved document, so
// scale down large scans and photos. This is still more than 300 DPI for an
// image which is as wide as a third of an A4 page.
const MAX_IMAGE_SIDE: f64 = 1600.0;

// Distance between images that are dropped together
const CASCADE_OFFSET: f64 = 20.0;

/// Whether `file` is an image that can be inserted into a document, rather than
/// something to open: TIFF and DjVu files are documents.
pub fn is_insertable_image(file: &gio::File) -> bool {
    let Some(name) = file.basename() else {
        return false;
    };
    let (content_type, _) = gio::content_type_guess(Some(name), None::<&[u8]>);

    gio::content_type_get_mime_type(&content_type).is_some_and(|mime| {
        mime.starts_with("image/")
            && !mime.starts_with("image/tiff")
            && !mime.starts_with("image/vnd.djvu")
    })
}

fn surface_error(e: impl std::fmt::Display) -> glib::Error {
    glib::Error::new(gio::IOErrorEnum::Failed, &e.to_string())
}

pub(super) fn surface_from_pixbuf(
    pixbuf: &gdk_pixbuf::Pixbuf,
) -> Result<cairo_rs::ImageSurface, cairo_rs::Error> {
    let surface =
        cairo_rs::ImageSurface::create(cairo_rs::Format::ARgb32, pixbuf.width(), pixbuf.height())?;
    let cr = cairo_rs::Context::new(&surface)?;
    cr.set_source_pixbuf(pixbuf, 0.0, 0.0);
    cr.paint()?;
    drop(cr);

    Ok(surface)
}

fn surface_from_texture(texture: &gdk::Texture) -> Result<cairo_rs::ImageSurface, glib::Error> {
    let mut surface =
        cairo_rs::ImageSurface::create(cairo_rs::Format::ARgb32, texture.width(), texture.height())
            .map_err(surface_error)?;
    let stride = surface.stride() as usize;

    // GDK downloads textures in the memory layout of cairo's ARGB32
    texture.download(&mut surface.data().map_err(surface_error)?, stride);

    Ok(surface)
}

async fn surface_from_file(file: &gio::File) -> Result<cairo_rs::ImageSurface, glib::Error> {
    let stream = file.read_future(glib::Priority::DEFAULT).await?;
    let pixbuf = gdk_pixbuf::Pixbuf::from_stream_future(&stream).await?;
    // Photos are often stored rotated
    let pixbuf = pixbuf.apply_embedded_orientation().unwrap_or(pixbuf);

    surface_from_pixbuf(&pixbuf).map_err(surface_error)
}

fn shrink_surface(
    surface: cairo_rs::ImageSurface,
) -> Result<cairo_rs::ImageSurface, cairo_rs::Error> {
    let (width, height) = (surface.width() as f64, surface.height() as f64);
    let scale = MAX_IMAGE_SIDE / width.max(height);

    if scale >= 1.0 {
        return Ok(surface);
    }

    let new_width = (width * scale).round().max(1.0);
    let new_height = (height * scale).round().max(1.0);
    let shrunk = cairo_rs::ImageSurface::create(
        cairo_rs::Format::ARgb32,
        new_width as i32,
        new_height as i32,
    )?;
    let cr = cairo_rs::Context::new(&shrunk)?;
    cr.scale(new_width / width, new_height / height);
    cr.set_source_surface(&surface, 0.0, 0.0)?;
    cr.source().set_filter(cairo_rs::Filter::Best);
    cr.paint()?;
    drop(cr);

    Ok(shrunk)
}

impl imp::PpsDocumentView {
    pub(crate) fn can_insert_image(&self) -> bool {
        self.obj().is_mapped()
            && self
                .document()
                .and_dynamic_cast::<DocumentAnnotations>()
                .is_ok_and(|d| d.can_add_annotation())
    }

    /// Add a stamp annotation centered on `center`, but entirely on the page.
    pub(super) fn add_stamp(
        &self,
        page: i32,
        center: (f64, f64),
        size: (f64, f64),
        surface: cairo_rs::ImageSurface,
    ) -> Option<Annotation> {
        let (page_width, page_height) = self.document()?.page_size(page);
        let x = (center.0 - size.0 / 2.0).min(page_width - size.0).max(0.0);
        let y = (center.1 - size.1 / 2.0).min(page_height - size.1).max(0.0);

        let mut start = papers_document::Point::new();
        start.set_x(x);
        start.set_y(y);

        let mut end = papers_document::Point::new();
        end.set_x(x + size.0);
        end.set_y(y + size.1);

        self.annots_context.add_annotation_sync(
            page,
            papers_document::AnnotationType::Stamp,
            &start,
            &end,
            &gdk::RGBA::TRANSPARENT,
            AddAnnotationData::Stamp(surface),
        )
    }

    fn insert_image(
        &self,
        page: i32,
        center: (f64, f64),
        surface: cairo_rs::ImageSurface,
    ) -> Result<(), glib::Error> {
        // The document may have been replaced while the image was loading
        let Some(document) = self.document().filter(|d| page < d.n_pages()) else {
            return Ok(());
        };
        let (page_width, page_height) = document.page_size(page);
        let (width, height) = (surface.width() as f64, surface.height() as f64);

        let scale = POINTS_PER_PIXEL
            .min(page_width * MAX_PAGE_FRACTION / width)
            .min(page_height * MAX_PAGE_FRACTION / height);
        let surface = shrink_surface(surface).map_err(surface_error)?;

        self.add_stamp(page, center, (width * scale, height * scale), surface);

        Ok(())
    }

    /// The page and the point on it for a point of the view, or the center of
    /// the current page if there is no page there.
    fn image_position(&self, view_point: Option<(f64, f64)>) -> Option<(i32, (f64, f64))> {
        let doc_point = view_point
            .filter(|(x, y)| self.view.contains(*x, *y))
            .and_then(|(x, y)| self.view.document_point_for_view_point(x, y));

        if let Some(doc_point) = doc_point {
            let point = doc_point.point_on_page();
            return Some((doc_point.page_index(), (point.x(), point.y())));
        }

        let page = self.model.page();
        let (width, height) = self.document()?.page_size(page);
        Some((page, (width / 2.0, height / 2.0)))
    }

    async fn insert_image_files(&self, files: Vec<gio::File>, page: i32, (x, y): (f64, f64)) {
        for (i, file) in files.iter().enumerate() {
            let offset = i as f64 * CASCADE_OFFSET;
            let result = surface_from_file(file)
                .await
                .and_then(|surface| self.insert_image(page, (x + offset, y + offset), surface));

            if let Err(e) = result {
                self.error_message(Some(&e), &gettext("Unable to insert image"));
            }
        }
    }

    pub(super) fn cmd_paste_image(&self) {
        if !self.can_insert_image() {
            return;
        }

        // From the context menu, paste where it was opened
        let view_point = self.popup_point.get().or_else(|| {
            Document::misc_get_pointer_position(&self.view.get()).map(|(x, y)| (x.into(), y.into()))
        });
        let Some((page, center)) = self.image_position(view_point) else {
            return;
        };

        let clipboard = self.obj().clipboard();
        let formats = clipboard.formats().union_deserialize_types();

        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if formats.contains_type(gdk::Texture::static_type()) {
                    let result =
                        clipboard
                            .read_texture_future()
                            .await
                            .and_then(|texture| match texture {
                                Some(texture) => {
                                    obj.insert_image(page, center, surface_from_texture(&texture)?)
                                }
                                None => Ok(()),
                            });

                    if let Err(e) = result {
                        obj.error_message(Some(&e), &gettext("Unable to insert image"));
                    }
                    return;
                }

                let mut files = Vec::new();
                if formats.contains_type(gdk::FileList::static_type()) {
                    match clipboard
                        .read_value_future(gdk::FileList::static_type(), glib::Priority::DEFAULT)
                        .await
                    {
                        Ok(value) => {
                            if let Ok(list) = value.get::<gdk::FileList>() {
                                files = list.files();
                            }
                        }
                        Err(e) => {
                            obj.error_message(Some(&e), &gettext("Unable to insert image"));
                            return;
                        }
                    }
                }

                // Unlike when dropping, there is no alternative to inserting
                // the file, so any image will do, even TIFF.
                if files.is_empty() {
                    obj.info_message(&gettext("There is no image in the clipboard"));
                } else {
                    obj.insert_image_files(files, page, center).await;
                }
            }
        ));
    }

    pub(super) fn drop_image_files(&self, files: Vec<gio::File>, x: f64, y: f64) {
        let Some((page, center)) = self.image_position(Some((x, y))) else {
            return;
        };

        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                obj.insert_image_files(files, page, center).await;
            }
        ));
    }

    pub(super) fn drop_texture(&self, texture: &gdk::Texture, x: f64, y: f64) {
        let Some((page, center)) = self.image_position(Some((x, y))) else {
            return;
        };

        if let Err(e) = surface_from_texture(texture)
            .and_then(|surface| self.insert_image(page, center, surface))
        {
            self.error_message(Some(&e), &gettext("Unable to insert image"));
        }
    }
}
