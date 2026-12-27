// ============================================================================
// Module:       strobe_app::llm_settings
// Description:  The AI provider connection: the saved choice, the API keys in
//               the operating system's credential store, and the Config that
//               the two make. No UI here.
//
// Dependencies: strobe-llm (the providers), keyring and keyring-core (the
//               credential store);
//               crate::prefs (the saved choice)
// ============================================================================

//! Bring your own key (D1354).
//!
//! The choice of provider, model, address and token budget is a preference
//! ([`LlmPref`], in `ui.toml`). The key is not: it lives in the operating
//! system's credential store, one entry per provider, and is read only when
//! a request is about to be made.
//!
//! [`config`] is the one way to a [`Config`]: what the chat calls before it
//! connects. It reads the store, which can block (a locked Secret Service
//! asks the person to unlock it), so call it off the UI thread.
//!
//! On Windows the entry is saved for this machine only (`Local` persistence),
//! so a key does not roam with a domain profile.
//!
//! A store that cannot be reached (a headless Linux session) is not a
//! failure of the app: it reads as "no key saved", with the reason to show.

use crate::prefs::LlmPref;
use std::collections::HashMap;
use std::sync::Mutex;
use strobe_llm::{ApiKey, CancelToken, Config, Error, Part, Provider};

/// The service name every entry is filed under in the credential store.
const SERVICE: &str = "Strobe AI provider";

/// A provider's name in `ui.toml` and in the credential store.
#[must_use]
pub const fn provider_key(provider: Provider) -> &'static str {
    match provider {
        Provider::Anthropic => "anthropic",
        Provider::OpenAi => "openai",
        Provider::Google => "google",
        Provider::OpenRouter => "openrouter",
        Provider::Ollama => "ollama",
        Provider::Custom => "custom",
    }
}

/// The provider [`provider_key`] names; the first one for anything else.
#[must_use]
pub fn provider_from_key(key: &str) -> Provider {
    Provider::ALL
        .into_iter()
        .find(|provider| provider_key(*provider) == key)
        .unwrap_or(Provider::Anthropic)
}

/// Whether the address is the person's to give. The hosted providers have one
/// address each, and a key is never sent anywhere else for them, whatever a
/// hand-edited `ui.toml` says.
#[must_use]
pub const fn takes_address(provider: Provider) -> bool {
    match provider {
        Provider::Ollama | Provider::Custom => true,
        Provider::Anthropic | Provider::OpenAi | Provider::Google | Provider::OpenRouter => false,
    }
}

/// Why the credential store did not do what was asked. It never holds a key:
/// only the store's own description of the failure.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("this computer's credential store is not available ({0})")]
pub struct StoreError(String);

/// Where keys are kept.
pub trait KeyStore: Send + Sync {
    /// The key saved for `provider`; `None` when there is none.
    fn load(&self, provider: Provider) -> Result<Option<ApiKey>, StoreError>;
    /// Saves `key` for `provider`, over any that was there.
    fn save(&self, provider: Provider, key: &str) -> Result<(), StoreError>;
    /// Removes `provider`'s key. Removing one that is not there is fine.
    fn remove(&self, provider: Provider) -> Result<(), StoreError>;
}

/// The operating system's store: Windows Credential Manager, the macOS
/// Keychain, or the desktop's Secret Service.
#[derive(Debug, Clone)]
pub struct SystemKeys {
    service: String,
}

impl Default for SystemKeys {
    fn default() -> Self {
        Self::new(SERVICE)
    }
}

impl SystemKeys {
    /// Entries filed under `service`; the app's own is [`Default`].
    #[must_use]
    pub fn new(service: &str) -> Self {
        Self {
            service: service.to_owned(),
        }
    }

    /// `provider`'s entry. `keyring`'s own `Entry` cannot say how long
    /// Windows keeps a credential or where, and its default follows a roaming
    /// profile to other machines, so the entry is made with `keyring-core`.
    fn entry(&self, provider: Provider) -> Result<keyring_core::Entry, StoreError> {
        // Sets the system's store as the default, once.
        keyring::Entry::store_status()
            .as_ref()
            .map_err(|error| StoreError(error.to_string()))?;
        let user = provider_key(provider);
        // Only Windows' store knows the modifier; the others refuse it.
        if cfg!(windows) {
            let local = HashMap::from([("persistence", "Local")]);
            keyring_core::Entry::new_with_modifiers(&self.service, user, &local)
        } else {
            keyring_core::Entry::new(&self.service, user)
        }
        .map_err(store_error)
    }
}

/// The store's error in its own words. `Display` only: one of keyring's
/// errors carries the stored bytes, and `Debug` would print them.
fn store_error(error: keyring::Error) -> StoreError {
    StoreError(error.to_string())
}

impl KeyStore for SystemKeys {
    fn load(&self, provider: Provider) -> Result<Option<ApiKey>, StoreError> {
        match self.entry(provider)?.get_password() {
            Ok(key) => Ok(ApiKey::new(&key)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(store_error(error)),
        }
    }

    fn save(&self, provider: Provider, key: &str) -> Result<(), StoreError> {
        self.entry(provider)?
            .set_password(key.trim())
            .map_err(store_error)
    }

    fn remove(&self, provider: Provider) -> Result<(), StoreError> {
        match self.entry(provider)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(store_error(error)),
        }
    }
}

/// Keys kept in memory, for tests; [`MemoryKeys::unavailable`] stands for a
/// machine with no store.
#[derive(Default)]
pub struct MemoryKeys {
    keys: Mutex<HashMap<&'static str, String>>,
    broken: bool,
}

impl MemoryKeys {
    /// A store that refuses everything.
    #[must_use]
    pub fn unavailable() -> Self {
        Self {
            keys: Mutex::default(),
            broken: true,
        }
    }

    fn keys(&self) -> Result<std::sync::MutexGuard<'_, HashMap<&'static str, String>>, StoreError> {
        if self.broken {
            return Err(StoreError("no store".to_owned()));
        }
        self.keys
            .lock()
            .map_err(|_| StoreError("poisoned".to_owned()))
    }
}

impl KeyStore for MemoryKeys {
    fn load(&self, provider: Provider) -> Result<Option<ApiKey>, StoreError> {
        Ok(self
            .keys()?
            .get(provider_key(provider))
            .and_then(|key| ApiKey::new(key)))
    }

    fn save(&self, provider: Provider, key: &str) -> Result<(), StoreError> {
        self.keys()?
            .insert(provider_key(provider), key.trim().to_owned());
        Ok(())
    }

    fn remove(&self, provider: Provider) -> Result<(), StoreError> {
        self.keys()?.remove(provider_key(provider));
        Ok(())
    }
}

/// What is missing before a request can be made.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotSetUp {
    /// A custom server with no address.
    #[error("Set the server's address in Settings, under AI.")]
    NoAddress,
    /// No model named.
    #[error("Choose a model in Settings, under AI.")]
    NoModel,
    /// The provider needs a key and none is saved.
    #[error("Save your {} API key in Settings, under AI.", .0.label())]
    NoKey(Provider),
    /// The provider needs a key and the store cannot be read.
    #[error("No API key can be read: {0}.")]
    Store(#[from] StoreError),
}

/// Who to ask and how to reach them: a [`Config`] without the model.
#[derive(Debug)]
pub struct Endpoint {
    /// Who answers.
    pub provider: Provider,
    /// The saved key, if any.
    pub key: Option<ApiKey>,
    /// The address, where the person gives one.
    pub base_url: Option<String>,
}

/// The provider, key and address of `pref`: enough to ask for the models.
pub fn endpoint(pref: &LlmPref, keys: &dyn KeyStore) -> Result<Endpoint, NotSetUp> {
    let provider = provider_from_key(&pref.provider);
    let base_url = Some(pref.base_url.trim())
        .filter(|url| takes_address(provider) && !url.is_empty())
        .map(str::to_owned);
    if provider.default_base_url().is_none() && base_url.is_none() {
        return Err(NotSetUp::NoAddress);
    }
    let key = match keys.load(provider) {
        Ok(key) => key,
        // A server that needs no key works on a machine with no store.
        Err(_) if !provider.needs_key() => None,
        Err(error) => return Err(error.into()),
    };
    if key.is_none() && provider.needs_key() {
        return Err(NotSetUp::NoKey(provider));
    }
    Ok(Endpoint {
        provider,
        key,
        base_url,
    })
}

/// The [`Config`] to connect with, or what is still missing. It reads the
/// credential store, so call it off the UI thread.
pub fn config(pref: &LlmPref, keys: &dyn KeyStore) -> Result<Config, NotSetUp> {
    let model = pref.model.trim();
    if model.is_empty() {
        return Err(NotSetUp::NoModel);
    }
    let Endpoint {
        provider,
        key,
        base_url,
    } = endpoint(pref, keys)?;
    Ok(Config {
        provider,
        key,
        model: model.to_owned(),
        base_url,
        max_tokens: pref.max_tokens.filter(|budget| *budget > 0),
    })
}

/// Sends one very short message and reads the answer: the address, the key,
/// the model and the budget all have to be right. A paid provider bills it.
pub fn test_connection(config: Config, cancel: &CancelToken) -> Result<(), Error> {
    let mut author = strobe_llm::connect(config)?;
    author.start("This is a connection test.");
    let turn = vec![Part::Text("Reply with the word OK.".to_owned())];
    author.send(turn, cancel, &mut |_| {}).map(|_| ())
}

/// An error as a person reads it: what kind it is, then the provider's words.
#[must_use]
pub fn plain_words(error: &Error) -> String {
    match error {
        Error::Auth(text) => format!("The API key was not accepted. {text}"),
        Error::Insecure(text) => format!("Nothing was sent: {text}"),
        Error::RateLimited(text) => {
            format!("Too many requests, or the provider is busy. Try again shortly. {text}")
        }
        Error::Refused(text) => format!("The model declined to answer. {text}"),
        Error::Truncated(text) => {
            format!("The answer was cut off; try a larger token budget. {text}")
        }
        Error::Network(text) => format!("Could not reach the provider. {text}"),
        Error::Cancelled => "Cancelled.".to_owned(),
        Error::Other(text) => format!("It did not work: {text}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, ensure};

    fn pref(provider: Provider, model: &str) -> LlmPref {
        LlmPref {
            provider: provider_key(provider).to_owned(),
            model: model.to_owned(),
            ..LlmPref::default()
        }
    }

    #[test]
    fn a_key_is_saved_read_and_removed_per_provider() -> Result<()> {
        let keys = MemoryKeys::default();
        ensure!(keys.load(Provider::OpenAi)?.is_none(), "none at first");
        keys.save(Provider::OpenAi, "  test-value  ")?;
        ensure!(keys.load(Provider::OpenAi)?.is_some(), "saved");
        ensure!(keys.load(Provider::Google)?.is_none(), "one entry each");
        keys.remove(Provider::OpenAi)?;
        keys.remove(Provider::OpenAi)?;
        ensure!(keys.load(Provider::OpenAi)?.is_none(), "removed");
        Ok(())
    }

    #[test]
    fn every_provider_has_its_own_name_that_reads_back() {
        for provider in Provider::ALL {
            assert_eq!(
                provider_from_key(provider_key(provider)),
                provider,
                "the name reads back"
            );
        }
    }

    #[test]
    fn what_is_missing_is_named() -> Result<()> {
        let keys = MemoryKeys::default();
        let got = config(&pref(Provider::Anthropic, "m"), &keys);
        ensure!(
            matches!(got, Err(NotSetUp::NoKey(Provider::Anthropic))),
            "{got:?}"
        );
        let got = config(&pref(Provider::Anthropic, "  "), &keys);
        ensure!(matches!(got, Err(NotSetUp::NoModel)), "{got:?}");
        let got = config(&pref(Provider::Custom, "m"), &keys);
        ensure!(matches!(got, Err(NotSetUp::NoAddress)), "{got:?}");
        let got = config(&pref(Provider::Google, "m"), &MemoryKeys::unavailable());
        ensure!(matches!(got, Err(NotSetUp::Store(_))), "{got:?}");
        let got = config(&pref(Provider::Ollama, "m"), &MemoryKeys::unavailable());
        ensure!(got.is_ok(), "no key is needed for Ollama: {got:?}");
        keys.save(Provider::Anthropic, "test-value")?;
        let got = config(&pref(Provider::Anthropic, " m "), &keys)?;
        ensure!(got.model == "m" && got.key.is_some(), "{got:?}");
        Ok(())
    }

    #[test]
    fn a_hosted_providers_key_goes_to_its_own_address_only() -> Result<()> {
        let keys = MemoryKeys::default();
        keys.save(Provider::OpenAi, "test-value")?;
        let mut choice = pref(Provider::OpenAi, "m");
        choice.base_url = "https://elsewhere.example".to_owned();
        choice.max_tokens = Some(0);
        let got = config(&choice, &keys)?;
        ensure!(
            got.base_url.is_none(),
            "the saved address is ignored: {got:?}"
        );
        ensure!(
            got.max_tokens.is_none(),
            "a budget of zero is none: {got:?}"
        );
        Ok(())
    }
}
