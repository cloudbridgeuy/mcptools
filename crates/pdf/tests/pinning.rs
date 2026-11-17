use lopdf::{dictionary, Document, Object, Stream};
use pdf::{ImageFormat, ImageId, ParsedDocument};

const G4_8X2: [u8; 5] = [0x36, 0xF0, 0x01, 0x00, 0x10];

fn build_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();

    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });

    let image_id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => 8,
            "Height" => 2,
            "ColorSpace" => "DeviceGray",
            "BitsPerComponent" => 1,
            "Filter" => "CCITTFaxDecode",
            "DecodeParms" => dictionary! { "K" => -1, "Columns" => 8, "Rows" => 2 },
        },
        G4_8X2.to_vec(),
    ));

    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        b"BT /F1 12 Tf 72 700 Td (Hello pinned world) Tj ET".to_vec(),
    ));

    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Contents" => content_id,
        "Resources" => dictionary! {
            "Font" => dictionary! { "F1" => font_id },
            "XObject" => dictionary! { "Im1" => image_id },
        },
    });

    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
        }),
    );

    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn page_content_text_is_extracted() {
    let parsed = ParsedDocument::from_bytes(&build_pdf()).unwrap();
    let section = parsed.read_section(None).unwrap();
    assert!(
        section.text.contains("Hello pinned world"),
        "{}",
        section.text
    );
}

#[test]
fn ccitt_g4_image_decodes_to_png() {
    let parsed = ParsedDocument::from_bytes(&build_pdf()).unwrap();
    let image = parsed.get_image(&ImageId::new("Im1")).unwrap();
    assert_eq!(image.format, ImageFormat::Png);
    assert_eq!(&image.bytes[..8], b"\x89PNG\r\n\x1a\n");

    let decoded = image::load_from_memory(&image.bytes).unwrap().to_luma8();
    assert_eq!(decoded.dimensions(), (8, 2));
    let row: Vec<u8> = (0..8).map(|x| decoded.get_pixel(x, 0)[0]).collect();
    let second: Vec<u8> = (0..8).map(|x| decoded.get_pixel(x, 1)[0]).collect();
    assert_eq!(row, second);
    assert!(row[..4].iter().all(|&p| p == row[0]));
    assert!(row[4..].iter().all(|&p| p == row[7]));
    assert_ne!(row[0], row[7]);
}

#[test]
fn page_images_are_listed() {
    let parsed = ParsedDocument::from_bytes(&build_pdf()).unwrap();
    let images = parsed.list_section_images(None).unwrap();
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].id.as_str(), "Im1");
}

#[test]
fn missing_image_is_not_found() {
    let parsed = ParsedDocument::from_bytes(&build_pdf()).unwrap();
    assert!(parsed.get_image(&ImageId::new("Nope")).is_err());
}
