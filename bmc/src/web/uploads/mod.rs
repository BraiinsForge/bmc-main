// Copyright (C) 2026  Braiins Forge s.r.o.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.
//
// Braiins Systems s.r.o. and Braiins Forge s.r.o. each reserve the right
// to grant any party a license to this program, or any part thereof,
// under any terms, and such a grant shall be considered distinct from
// the grant above.

//! `PUT` and `GET /api/uploads/{hash}`: the files widget params name by hash.

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::put;
use bmc_field_schema::{FileFormat, FileHash};
use bmc_upgrade::widget_package::{ArchiveStream, deadline_archive, limit_reader};
use futures::TryStreamExt as _;
use serde::{Deserialize, Serialize};
use tokio_util::io::{ReaderStream, StreamReader};
use tracing::{error, warn};

use super::no_password::NoPasswordLayer;
use super::session::{SessionLayer, extract_session};
use crate::session::Manager as SessionManager;
use crate::uploads::{
    MAX_UPLOAD_BYTES, StoreError, UploadRefusal, UploadStore, discard, media_type,
    store_upload,
};

pub(crate) const PATH: &str = "/api/uploads/{hash}";

/// A hash names one original picture.
/// A re-upload after a sweep may re-encode it to other bytes, but they show the same picture.
const CACHE_CONTROL: &str = "private, max-age=31536000, immutable";

pub(crate) fn router<S: SessionManager>(
    session_manager: Arc<S>,
    store: Arc<UploadStore>,
) -> Router {
    Router::new()
        .route(PATH, put(put_upload::<S>).get(get_upload::<S>))
        .with_state(store)
        .layer(SessionLayer::new(session_manager.clone()))
        .layer(NoPasswordLayer::new(session_manager))
        .layer(tower_cookies::CookieManagerLayer::new())
}

#[derive(Debug, Deserialize)]
struct UploadQuery {
    format: FileFormat,
}

/// Why an upload was refused; the web app words it.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Reason {
    BadHash,
    Unsupported,
    TooLarge,
    TooManyPixels,
    NoSpace,
    Aborted,
    Internal,
}

impl From<UploadRefusal> for Reason {
    fn from(refusal: UploadRefusal) -> Self {
        match refusal {
            UploadRefusal::Unsupported => Self::Unsupported,
            UploadRefusal::TooLarge => Self::TooLarge,
            UploadRefusal::TooManyPixels => Self::TooManyPixels,
            UploadRefusal::NoSpace => Self::NoSpace,
        }
    }
}

impl Reason {
    fn status(self) -> StatusCode {
        match self {
            Self::BadHash | Self::Aborted => StatusCode::BAD_REQUEST,
            Self::Unsupported => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Self::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::TooManyPixels => StatusCode::UNPROCESSABLE_ENTITY,
            Self::NoSpace => StatusCode::INSUFFICIENT_STORAGE,
            Self::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

#[derive(Debug, Serialize)]
struct Refused {
    reason: Reason,
}

fn refused(reason: Reason) -> Response {
    (reason.status(), Json(Refused { reason })).into_response()
}

async fn put_upload<S: SessionManager>(
    State(store): State<Arc<UploadStore>>,
    Path(hash): Path<String>,
    query: Result<Query<UploadQuery>, QueryRejection>,
    request: Request,
) -> Response {
    if extract_session::<S>(request.headers(), request.extensions()).is_err() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(hash) = FileHash::parse(&hash) else {
        warn!(?hash, "refused an upload with a malformed hash");
        return refused(Reason::BadHash);
    };
    let format = match query {
        Ok(Query(UploadQuery { format })) => format,
        Err(rejection) => {
            warn!(rejection = ?rejection.body_text(), "refused an upload of an unknown format");
            return refused(Reason::Unsupported);
        }
    };
    let content_type = request.headers().get(header::CONTENT_TYPE);
    if content_type.map(HeaderValue::as_bytes) != Some(media_type(format).as_bytes()) {
        warn!(
            ?content_type,
            expected = media_type(format),
            "refused an upload of another media type"
        );
        return refused(Reason::Unsupported);
    }
    let body: ArchiveStream = Box::pin(StreamReader::new(
        request
            .into_body()
            .into_data_stream()
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::ConnectionAborted, error)),
    ));
    let upload = limit_reader(deadline_archive(body), MAX_UPLOAD_BYTES as u64);
    let keeper = Arc::clone(&store);
    let kept = hash.clone();
    let stored = match tokio::task::spawn_blocking(move || keeper.keep(&kept))
        .await
        .expect("BUG: keeping an upload does not panic")
    {
        // The device holds this picture, yet the body is still read:
        // hyper closes a connection whose request body is left unread,
        // and the reset that follows can lose the answer before the browser reads it.
        Ok(true) => discard(upload).await,
        Ok(false) => store_upload(&store, hash, format, upload).await,
        Err(io_error) => {
            error!(error = %io_error, "failed to keep an upload");
            return refused(Reason::Internal);
        }
    };
    match stored {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(StoreError::Refused(refusal)) => {
            warn!(%refusal, "refused an upload");
            refused(refusal.into())
        }
        Err(StoreError::Aborted) => {
            warn!("an upload ended before its last byte");
            refused(Reason::Aborted)
        }
        Err(StoreError::Io(io_error)) => {
            error!(error = %io_error, "failed to store an upload");
            refused(Reason::Internal)
        }
    }
}

async fn get_upload<S: SessionManager>(
    State(store): State<Arc<UploadStore>>,
    Path(hash): Path<String>,
    request: Request,
) -> Response {
    if extract_session::<S>(request.headers(), request.extensions()).is_err() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(hash) = FileHash::parse(&hash) else {
        return refused(Reason::BadHash);
    };
    match tokio::fs::File::open(store.path_of(&hash)).await {
        Ok(file) => (
            [
                (header::CONTENT_TYPE, media_type(FileFormat::Image)),
                (header::CACHE_CONTROL, CACHE_CONTROL),
                // As `handle_widget_icon` serves an untrusted file: never sniffed, never run as a page.
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (header::CONTENT_SECURITY_POLICY, "sandbox"),
            ],
            Body::from_stream(ReaderStream::new(file)),
        )
            .into_response(),
        Err(io_error) if io_error.kind() == std::io::ErrorKind::NotFound => {
            StatusCode::NOT_FOUND.into_response()
        }
        Err(io_error) => {
            error!(error = %io_error, "failed to read an upload");
            refused(Reason::Internal)
        }
    }
}

#[cfg(test)]
mod tests;
