//! Ouvre toute image que macOS sait lire (JPEG, HEIC, TIFF, PNG, RAW…) par ImageIO :
//! l'EXIF appliqué, convertie vers sRGB par ColorSync, aplatie sur blanc.

use std::ffi::c_void;
use std::os::macos::fs::MetadataExt;
use std::path::Path;
use std::sync::Arc;

use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_foundation::url::{CFURL, CFURLRef};
use core_graphics::base::{kCGBitmapByteOrderDefault, kCGImageAlphaPremultipliedLast};
use core_graphics::color_space::{CGColorSpace, kCGColorSpaceSRGB};
use core_graphics::context::CGContext;
use core_graphics::data_provider::CGDataProvider;
use core_graphics::geometry::{CGPoint, CGRect, CGSize};
use core_graphics::image::CGImage;
use core_graphics::sys::CGImageRef;
use foreign_types::ForeignType;

use crate::engine::Rgb;
use crate::i18n::trf;

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    fn CGImageDestinationCreateWithURL(url: CFURLRef, kind: CFStringRef, count: usize, options: CFDictionaryRef) -> *const c_void;
    fn CGImageDestinationAddImage(destination: *const c_void, image: CGImageRef, properties: CFDictionaryRef);
    fn CGImageDestinationFinalize(destination: *const c_void) -> bool;
    static kCGImageDestinationLossyCompressionQuality: CFStringRef;
    fn CGImageSourceCreateWithURL(url: CFURLRef, options: CFDictionaryRef) -> *const c_void;
    fn CGImageSourceCreateThumbnailAtIndex(source: *const c_void, index: usize, options: CFDictionaryRef) -> CGImageRef;
    fn CGImageSourceCopyPropertiesAtIndex(source: *const c_void, index: usize, options: CFDictionaryRef) -> CFDictionaryRef;
    static kCGImageSourceCreateThumbnailFromImageAlways: CFStringRef;
    static kCGImageSourceCreateThumbnailWithTransform: CFStringRef;
    static kCGImageSourceThumbnailMaxPixelSize: CFStringRef;
    static kCGImagePropertyPixelWidth: CFStringRef;
    static kCGImagePropertyPixelHeight: CFStringRef;
}

/// `longest` borne le grand côté ; sans borne, l'image garde sa taille.
pub fn load(path: &Path, longest: Option<usize>) -> Result<Rgb, String> {
    let fail = || trf("Image illisible : {}", &[&path.display()]);
    let url = CFURL::from_path(path, false).ok_or_else(fail)?;
    // SAFETY: appels ImageIO documentés ; chaque objet créé passe sous la garde d'un wrapper CF, ou est libéré ci-dessous.
    unsafe {
        let source = CGImageSourceCreateWithURL(url.as_concrete_TypeRef(), std::ptr::null());
        if source.is_null() {
            return Err(fail());
        }
        let source = CFType::wrap_under_create_rule(source as _);
        let native = native_longest(source.as_CFTypeRef() as _).ok_or_else(fail)?;
        let size = longest.map_or(native, |l| l.min(native));
        let key = |k: CFStringRef| CFString::wrap_under_get_rule(k);
        let options = CFDictionary::from_CFType_pairs(&[
            (key(kCGImageSourceCreateThumbnailFromImageAlways), CFBoolean::true_value().as_CFType()),
            (key(kCGImageSourceCreateThumbnailWithTransform), CFBoolean::true_value().as_CFType()),
            (key(kCGImageSourceThumbnailMaxPixelSize), CFNumber::from(size as i64).as_CFType()),
        ]);
        let image = CGImageSourceCreateThumbnailAtIndex(source.as_CFTypeRef() as _, 0, options.as_concrete_TypeRef());
        if image.is_null() {
            return Err(fail());
        }
        let image = CGImage::from_ptr(image as _);
        Ok(flatten(&image))
    }
}

/// Écrit un JPEG sRGB : c'est le cache des aperçus, jamais ce qui part à l'imprimante.
pub fn save_jpeg(rgb: &Rgb, path: &Path, quality: f64) -> Result<(), String> {
    let fail = || trf("Écriture impossible : {}", &[&path.display()]);
    let url = CFURL::from_path(path, false).ok_or_else(fail)?;
    let space = CGColorSpace::create_with_name(unsafe { kCGColorSpaceSRGB }).ok_or_else(fail)?;
    let provider = CGDataProvider::from_buffer(Arc::new(rgb.px.clone()));
    let image = CGImage::new(rgb.width, rgb.height, 8, 24, rgb.width * 3, &space, kCGBitmapByteOrderDefault, &provider, true, 0);
    // SAFETY: appels ImageIO documentés ; la destination suit la règle de création.
    unsafe {
        let destination = CGImageDestinationCreateWithURL(url.as_concrete_TypeRef(), CFString::from_static_string("public.jpeg").as_concrete_TypeRef(), 1, std::ptr::null());
        if destination.is_null() {
            return Err(fail());
        }
        let destination = CFType::wrap_under_create_rule(destination as _);
        let options = CFDictionary::from_CFType_pairs(&[(CFString::wrap_under_get_rule(kCGImageDestinationLossyCompressionQuality), CFNumber::from(quality).as_CFType())]);
        CGImageDestinationAddImage(destination.as_CFTypeRef() as _, image.as_ptr() as _, options.as_concrete_TypeRef());
        if !CGImageDestinationFinalize(destination.as_CFTypeRef() as _) {
            return Err(fail());
        }
    }
    Ok(())
}

/// Le contenu est-il seulement sur iCloud ? Lire ses métadonnées ne déclenche aucun téléchargement.
pub fn is_dataless(path: &Path) -> bool {
    const SF_DATALESS: u32 = 0x4000_0000;
    std::fs::metadata(path).is_ok_and(|m| m.st_flags() & SF_DATALESS != 0)
}

unsafe fn native_longest(source: *const c_void) -> Option<usize> {
    // SAFETY: `source` est vivant chez l'appelant ; le dictionnaire suit la règle de création.
    unsafe {
        let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, std::ptr::null());
        if properties.is_null() {
            return None;
        }
        let properties: CFDictionary<CFString, CFType> = CFDictionary::wrap_under_create_rule(properties);
        let read = |k: CFStringRef| -> Option<i64> {
            properties.find(CFString::wrap_under_get_rule(k)).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_i64())
        };
        Some(read(kCGImagePropertyPixelWidth)?.max(read(kCGImagePropertyPixelHeight)?) as usize)
    }
}

fn flatten(image: &CGImage) -> Rgb {
    let (width, height) = (image.width(), image.height());
    let space = CGColorSpace::create_with_name(unsafe { kCGColorSpaceSRGB }).expect("sRGB");
    let mut context = CGContext::create_bitmap_context(None, width, height, 8, width * 4, &space, kCGBitmapByteOrderDefault | kCGImageAlphaPremultipliedLast);
    let rect = CGRect::new(&CGPoint::new(0.0, 0.0), &CGSize::new(width as f64, height as f64));
    context.set_rgb_fill_color(1.0, 1.0, 1.0, 1.0);
    context.fill_rect(rect);
    context.draw_image(rect, image);
    let row = context.bytes_per_row();
    let data = context.data();
    let mut out = Rgb::filled(width, height, 255);
    for y in 0..height {
        for x in 0..width {
            let (from, to) = (y * row + x * 4, (y * width + x) * 3);
            out.px[to..to + 3].copy_from_slice(&data[from..from + 3]);
        }
    }
    out
}
