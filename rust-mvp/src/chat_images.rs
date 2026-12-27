use crate::{Api, App, bad, missing};
use axum::{
    extract::{Path, State},
    http::header,
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

pub const MAX_IMAGES: usize = 4;
pub const MAX_IMAGE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_REQUEST_BYTES: usize = MAX_TOTAL_BYTES * 4 / 3 + 32 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageInput {
    mime: String,
    base64: String,
}

pub struct Image {
    pub mime: String,
    pub bytes: Vec<u8>,
}

pub fn validate(images: Vec<ImageInput>) -> Api<Vec<Image>> {
    if images.len() > MAX_IMAGES {
        return Err(bad("Podés adjuntar hasta cuatro imágenes por mensaje."));
    }
    let mut total = 0;
    images
        .into_iter()
        .map(|input| {
            if input.base64.len() > MAX_IMAGE_BYTES.div_ceil(3) * 4 {
                return Err(bad("Cada imagen puede pesar hasta 4 MB."));
            }
            let bytes = STANDARD
                .decode(input.base64)
                .map_err(|_| bad("El contenido de la imagen no es válido."))?;
            if bytes.len() > MAX_IMAGE_BYTES {
                return Err(bad("Cada imagen puede pesar hasta 4 MB."));
            }
            let matches_type = match input.mime.as_str() {
                "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
                "image/jpeg" => bytes.starts_with(b"\xff\xd8\xff"),
                "image/webp" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
                _ => false,
            };
            total += bytes.len();
            if total > MAX_TOTAL_BYTES {
                return Err(bad("Las imágenes pueden pesar hasta 8 MB en total."));
            }
            if !matches_type {
                return Err(bad(
                    "Adjuntá una imagen válida en formato PNG, JPEG o WebP.",
                ));
            }
            Ok(Image {
                mime: input.mime,
                bytes,
            })
        })
        .collect()
}

impl Image {
    pub fn provider_part(&self) -> Value {
        let extension = match self.mime.as_str() {
            "image/jpeg" => "jpg",
            "image/webp" => "webp",
            _ => "png",
        };
        json!({
            "type":"file",
            "mime":self.mime,
            "filename": format!("captura.{extension}"),
            "url": format!("data:{};base64,{}", self.mime, STANDARD.encode(&self.bytes)),
        })
    }
}

pub async fn serve(
    State(app): State<Arc<App>>,
    Path((id, slot)): Path<(String, u8)>,
) -> Api<Response> {
    let image = app.db.chat_image(&id, slot)?.ok_or_else(missing)?;
    Ok(([(header::CONTENT_TYPE, image.mime.as_str())], image.bytes).into_response())
}
