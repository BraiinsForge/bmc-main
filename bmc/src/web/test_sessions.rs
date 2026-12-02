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

//! A session manager that knows one cookie,
//! for driving routes through their session layers.

use std::sync::Arc;

use tower_cookies::Cookie;

use crate::session;

pub(crate) const SESSION_COOKIE: &str = "session=valid";

#[derive(Debug, Clone)]
pub(crate) struct StubSession;

impl session::Handle for StubSession {
    fn is_valid(&self) -> bool {
        true
    }
    fn id(&self) -> String {
        "test-session".to_owned()
    }
}

/// Knows one session cookie.
/// With a password set it refuses the no-password layer's login,
/// so a request without the cookie stays anonymous;
/// without one, the layer logs every request in.
#[derive(Debug, Default)]
pub(crate) struct OneSession {
    password_set: bool,
}

impl OneSession {
    pub(crate) fn locked() -> Arc<Self> {
        Arc::new(Self { password_set: true })
    }

    pub(crate) fn open() -> Arc<Self> {
        Arc::new(Self {
            password_set: false,
        })
    }
}

#[async_trait::async_trait]
impl session::Manager for OneSession {
    type Error = std::io::Error;
    type Session = StubSession;
    const SESSION_TIMEOUT: u32 = 0;

    async fn login(
        &self,
        _password: &str,
    ) -> Result<Cookie<'static>, session::LoginError<Self::Error>> {
        if self.password_set {
            Err(session::LoginError::BadCredentials)
        } else {
            Ok(Cookie::parse(SESSION_COOKIE).expect("BUG: static cookie"))
        }
    }
    async fn logout(&self, _session: Self::Session) -> Result<Cookie<'static>, Self::Error> {
        unimplemented!("BUG: the upload never logs out")
    }
    async fn logout_all_related(&self, _session: Self::Session) -> Result<(), Self::Error> {
        unimplemented!("BUG: the upload never logs out")
    }
    async fn extend(&self, _session: Self::Session) -> Result<Cookie<'static>, Self::Error> {
        Ok(Cookie::parse(SESSION_COOKIE).expect("BUG: static cookie"))
    }
    async fn find(&self, cookies: &[Cookie<'_>]) -> Result<Self::Session, Self::Error> {
        let expected = Cookie::parse(SESSION_COOKIE).expect("BUG: static cookie");
        cookies
            .iter()
            .any(|cookie| cookie.name() == expected.name() && cookie.value() == expected.value())
            .then_some(StubSession)
            .ok_or_else(|| std::io::Error::other("no session"))
    }
}
