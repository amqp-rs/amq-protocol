pub use crate::uri::SASLMechanism;
use crate::{
    types::{AMQPValue, FieldTable, LongString, Redacted, generation::gen_field_table},
    uri::AMQPUserInfo,
};

use std::{error, fmt};

/// Why [Credentials::try_sasl_auth_string] cannot encode the credentials
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CredentialsError {
    /// SASL PLAIN separates the username and the password with NUL, so
    /// neither can contain one
    NulInPlainCredentials,
    /// The credentials do not fit the length prefixes of the mechanism's
    /// encoding
    TooLong,
}

impl fmt::Display for CredentialsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NulInPlainCredentials => "SASL PLAIN credentials must not contain NUL",
            Self::TooLong => "credentials are too long for the SASL mechanism",
        })
    }
}

impl error::Error for CredentialsError {}

/// Structure holding the username and password for authentication
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    username: LongString,
    password: LongString,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("username", &self.username)
            .field("password", &Redacted)
            .finish()
    }
}

impl Credentials {
    /// Create a new Credentials instance with the given username and password
    #[must_use]
    pub fn new(username: LongString, password: LongString) -> Self {
        Self { username, password }
    }

    /// Get the username
    #[must_use]
    pub fn username(&self) -> &LongString {
        &self.username
    }

    /// Get the password
    #[must_use]
    pub fn password(&self) -> &LongString {
        &self.password
    }

    /// Get the SASL authentication String for the given SASL mechanism
    ///
    /// The credentials are not checked: SASL PLAIN separates its fields with
    /// NUL, so a username or a password containing NUL shifts the fields the
    /// server reads. [Credentials::try_sasl_auth_string] refuses such
    /// credentials.
    ///
    /// # Panics
    ///
    /// With AMQPLAIN, when the credentials do not fit the length prefixes of
    /// its encoding, which count on 32 bits.
    #[must_use]
    pub fn sasl_auth_string(&self, mechanism: SASLMechanism) -> LongString {
        match mechanism {
            SASLMechanism::AMQPlain => self.amqplain_auth_string(),
            SASLMechanism::Anonymous | SASLMechanism::External => LongString::default(),
            SASLMechanism::Plain => [
                &[0][..],
                self.username.as_bytes(),
                &[0],
                self.password.as_bytes(),
            ]
            .concat()
            .into(),
            SASLMechanism::RabbitCrDemo => self.username.clone(),
        }
    }

    /// Get the SASL authentication String for the given SASL mechanism, or
    /// the reason why the credentials cannot be encoded for it
    ///
    /// Fails for SASL PLAIN when the username or the password contains NUL,
    /// which would shift the fields the server reads, and for AMQPLAIN when
    /// the credentials do not fit the length prefixes of its encoding. It
    /// gives what [Credentials::sasl_auth_string] gives otherwise.
    pub fn try_sasl_auth_string(
        &self,
        mechanism: SASLMechanism,
    ) -> Result<LongString, CredentialsError> {
        match mechanism {
            SASLMechanism::AMQPlain => self.try_amqplain_auth_string(),
            SASLMechanism::Plain
                if self.username.as_bytes().contains(&0)
                    || self.password.as_bytes().contains(&0) =>
            {
                Err(CredentialsError::NulInPlainCredentials)
            }
            SASLMechanism::Anonymous
            | SASLMechanism::External
            | SASLMechanism::Plain
            | SASLMechanism::RabbitCrDemo => Ok(self.sasl_auth_string(mechanism)),
        }
    }

    /// Get the expected challenge for RabbitCrDemo mechanism
    #[must_use]
    pub fn rabbit_cr_demo_challenge(&self) -> &'static str {
        "Please tell me your password"
    }

    /// Get the answer we need to give to the server for the RabbitCrDemo mechanism
    #[must_use]
    pub fn rabbit_cr_demo_answer(&self) -> LongString {
        [&b"My password is "[..], self.password.as_bytes()]
            .concat()
            .into()
    }

    fn amqplain_auth_string(&self) -> LongString {
        self.try_amqplain_auth_string()
            .expect("failed to serialize AMQPLAIN auth string")
    }

    fn try_amqplain_auth_string(&self) -> Result<LongString, CredentialsError> {
        let mut table = FieldTable::default();
        table.insert("LOGIN".into(), AMQPValue::LongString(self.username.clone()));
        table.insert(
            "PASSWORD".into(),
            AMQPValue::LongString(self.password.clone()),
        );
        let (buf, _) = gen_field_table(&table)(Vec::new().into())
            .map_err(|_| CredentialsError::TooLong)?
            .into_inner();
        // skip the FieldTable length prefix (4 bytes)
        Ok(buf[4..].to_vec().into())
    }
}

impl Default for Credentials {
    fn default() -> Self {
        Self::new("guest".into(), "guest".into())
    }
}

impl From<AMQPUserInfo> for Credentials {
    fn from(user_info: AMQPUserInfo) -> Self {
        Self {
            username: user_info.username.into(),
            password: user_info.password.into(),
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_amqplain() {
        assert_eq!(
            Credentials::default().amqplain_auth_string(),
            "\u{5}LOGINS\u{0}\u{0}\u{0}\u{5}guest\u{8}PASSWORDS\u{0}\u{0}\u{0}\u{5}guest".into()
        );
    }

    #[test]
    fn binary_credentials_are_not_lossy() {
        let credentials = Credentials::new(vec![b'u', 0xff].into(), vec![b'p', 0xfe].into());
        assert_eq!(
            credentials
                .sasl_auth_string(SASLMechanism::Plain)
                .as_bytes(),
            &[0, b'u', 0xff, 0, b'p', 0xfe]
        );
        assert_eq!(
            credentials.rabbit_cr_demo_answer().as_bytes(),
            b"My password is p\xfe"
        );
    }

    #[test]
    fn try_sasl_auth_string_refuses_nul_in_plain_credentials() {
        for (credentials, unchecked) in [
            (
                Credentials::new("us\0er".into(), "password".into()),
                &b"\0us\0er\0password"[..],
            ),
            (
                Credentials::new("user".into(), "pass\0word".into()),
                &b"\0user\0pass\0word"[..],
            ),
        ] {
            assert_eq!(
                credentials.try_sasl_auth_string(SASLMechanism::Plain),
                Err(CredentialsError::NulInPlainCredentials)
            );
            // sasl_auth_string does not check
            assert_eq!(
                credentials
                    .sasl_auth_string(SASLMechanism::Plain)
                    .as_bytes(),
                unchecked
            );
            // The other mechanisms do not separate their fields with NUL
            for mechanism in [
                SASLMechanism::AMQPlain,
                SASLMechanism::Anonymous,
                SASLMechanism::External,
                SASLMechanism::RabbitCrDemo,
            ] {
                assert_eq!(
                    credentials.try_sasl_auth_string(mechanism),
                    Ok(credentials.sasl_auth_string(mechanism)),
                    "{mechanism}"
                );
            }
        }
        assert_eq!(
            CredentialsError::NulInPlainCredentials.to_string(),
            "SASL PLAIN credentials must not contain NUL"
        );
        assert_eq!(
            CredentialsError::TooLong.to_string(),
            "credentials are too long for the SASL mechanism"
        );
    }

    #[test]
    fn try_sasl_auth_string_gives_what_sasl_auth_string_gives() {
        for credentials in [
            Credentials::default(),
            Credentials::new(vec![b'u', 0xff].into(), vec![b'p', 0xfe].into()),
            Credentials::new("".into(), "".into()),
        ] {
            for mechanism in [
                SASLMechanism::AMQPlain,
                SASLMechanism::Anonymous,
                SASLMechanism::External,
                SASLMechanism::Plain,
                SASLMechanism::RabbitCrDemo,
            ] {
                assert_eq!(
                    credentials.try_sasl_auth_string(mechanism),
                    Ok(credentials.sasl_auth_string(mechanism)),
                    "{mechanism}"
                );
            }
        }
        assert_eq!(
            Credentials::default()
                .try_sasl_auth_string(SASLMechanism::Plain)
                .unwrap()
                .as_bytes(),
            b"\0guest\0guest"
        );
    }

    #[test]
    fn debug_hides_the_password() {
        let password = LongString::from("top-secret");
        // How the password would print if it leaked
        let leaked = format!("{password:?}");
        let debug = format!("{:?}", Credentials::new("user".into(), password));
        assert!(!debug.contains(&leaked));
        assert!(!debug.contains("top-secret"));
        assert!(debug.contains("password: \"[REDACTED]\""));
    }
}
