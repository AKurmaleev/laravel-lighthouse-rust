//! `@upload`: storing files from GraphQL multipart requests and passing their paths on.

use serde_json::Value as Json;

use crate::datasource::{Context, Row};
use crate::error::{Error, Result};
use crate::schema::{Document, HasDirectives, InputValueDef};

/// The key of the placeholder object a multipart request puts where a file goes.
pub(crate) const UPLOAD_KEY: &str = "__lighthouse_upload";

/// The file index of an `Upload` placeholder.
pub(crate) fn upload_index(value: &Json) -> Option<usize> {
    value
        .get(UPLOAD_KEY)
        .and_then(Json::as_u64)
        .and_then(|index| usize::try_from(index).ok())
}

/// Replace the `@upload` arguments' files with the paths they were stored at.
pub(crate) async fn store(
    document: &Document,
    defs: &[InputValueDef],
    args: &mut Row,
    context: &Context,
) -> Result<()> {
    for def in defs {
        let Some(value) = args.get_mut(&def.name) else { continue };

        if let Some(directive) = def.directive("upload") {
            let disk = directive.string("disk").map(str::to_owned);
            let path = directive.string("path").unwrap_or("/").trim_matches('/').to_owned();
            let public = directive.bool("public").unwrap_or(false);

            let mut targets: Vec<&mut Json> = match value {
                Json::Array(items) => items.iter_mut().collect(),
                other => vec![other],
            };
            for target in targets.iter_mut() {
                let Some(index) = upload_index(target) else { continue };
                let upload = context
                    .upload(index)
                    .cloned()
                    .ok_or_else(|| Error::client(format!("The upload {index} is missing from the request.")))?;
                let stored = context
                    .source()
                    .store_upload(upload, disk.clone(), path.clone(), public)
                    .await?;
                **target = Json::String(stored);
            }
            continue;
        }

        if let Some(ty) = document.get(def.ty.base())
            && let crate::schema::Kind::Input { fields } = &ty.kind
        {
            let fields = fields.clone();
            match value {
                Json::Object(row) => Box::pin(store(document, &fields, row, context)).await?,
                Json::Array(items) => {
                    for item in items {
                        if let Json::Object(row) = item {
                            Box::pin(store(document, &fields, row, context)).await?;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    Ok(())
}
