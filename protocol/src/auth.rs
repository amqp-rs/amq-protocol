pub use crate::uri::SASLMechanism;
use crate::{
    types::{AMQPValue, FieldTable, LongString, Redacted, generation::gen_field_table},
    uri::AMQPUserInfo,
};

/// Structure holding the username and password for authentication
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    username: LongString,
    password: LongString,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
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
        let mut table = FieldTable::default();
        table.insert("LOGIN".into(), AMQPValue::LongString(self.username.clone()));
        table.insert(
            "PASSWORD".into(),
            AMQPValue::LongString(self.password.clone()),
        );
        let (buf, _) = gen_field_table(&table)(Vec::new().into())
            .expect("failed to serialize AMQPLAIN auth string")
            .into_inner();
        // skip the FieldTable length prefix (4 bytes)
        buf[4..].to_vec().into()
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
