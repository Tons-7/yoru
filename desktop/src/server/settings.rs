use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::shows::Done;
use super::{Client, Raw, Reply, Route};

words! {
    Tracker { AniList = "anilist", MyAnimeList = "mal" }

    NameFrom { Own = "own", AniList = "anilist", MyAnimeList = "mal" }

    SyncMode { Merge = "merge", Replace = "replace" }
}

shapes! {
    Range { min: i64, max: i64, off: bool }

    Prefs {
        effective: BTreeMap<String, String>,
        defaults: BTreeMap<String, String>,
        overrides: BTreeMap<String, String>,
        ranges: BTreeMap<String, Range>,
    }

    Account {
        provider: Tracker,
        name: String,
        client_id: String,
        has_secret: bool,
        configured: bool,
        connected: bool,
        reconnect: bool,
        user: String,
        redirect: String,
        register: String,
        secret_required: bool,
        own_keys: bool,
        token_url: String,
        straight: bool,
        score_format: String,
    }

    Accounts { trackers: Vec<Account> }

    Connected { connected: bool, user: String }

    Synced { anime: i64, entries: i64, removed: i64 }

    Favourites { found: i64, matched: i64, favourited: i64, unmatched: i64 }

    Profile { name: String, name_from: NameFrom, shown: String, avatar: String, version: String }

    KnownSite { r#type: String, url: String, adult: bool, problem: String }

    Sites { sites: Vec<KnownSite>, saved: bool, config_path: String, kinds: Vec<String> }

    Tested { count: i64, ms: i64 }

    Rechecked { live: bool, cause: String, error: String }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Site {
    pub r#type: String,
    pub url: String,
    pub adult: bool,
}

impl From<&KnownSite> for Site {
    fn from(known: &KnownSite) -> Self {
        Self { r#type: known.r#type.clone(), url: known.url.clone(), adult: known.adult }
    }
}

impl Prefs {
    pub fn word(&self, key: &str) -> &str {
        let set = self.effective.get(key).filter(|value| !value.is_empty());
        set.or_else(|| self.defaults.get(key)).map_or("", String::as_str)
    }

    pub fn on(&self, key: &str) -> bool {
        self.word(key) == "true"
    }

    pub fn number(&self, key: &str) -> i64 {
        self.word(key).parse().unwrap_or_default()
    }

    pub fn list(&self, key: &str) -> Vec<String> {
        serde_json::from_str(self.word(key)).unwrap_or_default()
    }

    pub fn overridden(&self, key: &str) -> bool {
        self.overrides.get(key).is_some_and(|value| !value.is_empty())
    }
}

#[derive(Deserialize)]
struct KeySet {
    #[serde(default)]
    set: bool,
}

impl Client {
    pub fn prefs(&self, id: i64) -> Reply<Arc<Prefs>> {
        Ok(Arc::new(self.get(Route::to("/api/prefs").number("anime", id))?))
    }

    pub fn set_pref(&self, id: i64, key: &str, value: &str) -> Reply<()> {
        let mut body = json!({ "key": key, "value": value });
        if id != 0 {
            body["animeId"] = id.into();
        }
        self.post::<Done>("/api/prefs", body).map(|_| ())
    }

    pub fn accounts(&self) -> Reply<Vec<Account>> {
        Ok(self.get::<Accounts>("/api/trackers")?.trackers)
    }

    pub fn set_account_keys(&self, tracker: Tracker, id: &str, secret: Option<&str>) -> Reply<Vec<Account>> {
        let mut body = json!({ "provider": tracker, "clientId": id });
        if let Some(secret) = secret {
            body["clientSecret"] = secret.into();
        }
        Ok(self.post::<Accounts>("/api/trackers", body)?.trackers)
    }

    pub fn sign_in_link(&self, tracker: Tracker) -> String {
        self.link(match tracker {
            Tracker::MyAnimeList => "/api/mal/auth/login?from=app",
            _ => "/api/auth/login?from=app",
        })
    }

    pub fn sign_in_with_code(&self, token: &str) -> Reply<Connected> {
        self.within(60).post("/api/auth/token", json!({ "token": token }))
    }

    pub fn forget_sign_in(&self) -> Reply<()> {
        self.poke::<Done>("/api/auth/cancel").map(|_| ())
    }

    pub fn sign_out(&self, tracker: Tracker) -> Reply<Connected> {
        self.poke(match tracker {
            Tracker::MyAnimeList => "/api/mal/auth/logout",
            _ => "/api/auth/logout",
        })
    }

    pub fn sync(&self, mode: SyncMode) -> Reply<Synced> {
        self.within(600).poke(Route::to("/api/sync").text("mode", mode.word()))
    }

    pub fn import_mal_favourites(&self) -> Reply<Favourites> {
        self.within(300).poke("/api/mal/favourites/import")
    }

    pub fn recheck_catalogue(&self) -> Reply<Rechecked> {
        let told: Rechecked = self.within(60).once().poke("/api/anilist/recheck")?;
        if told.live {
            self.catalogue_back();
        }
        Ok(told)
    }

    pub fn profile(&self) -> Reply<Profile> {
        self.get("/api/profile")
    }

    pub fn set_profile_name(&self, name: Option<&str>, from: Option<NameFrom>) -> Reply<Profile> {
        let mut body = json!({});
        if let Some(name) = name {
            body["name"] = name.into();
        }
        if let Some(from) = from {
            body["from"] = from.word().into();
        }
        self.put("/api/profile/name", body)
    }

    pub fn profile_picture(&self, version: &str) -> Reply<Raw> {
        self.raw(Route::to("/api/profile/avatar").text("v", version).as_ref())
    }

    pub fn set_profile_picture(&self, data_url: &str) -> Reply<Profile> {
        self.put("/api/profile/avatar", json!({ "image": data_url }))
    }

    pub fn clear_profile_picture(&self) -> Reply<Profile> {
        self.delete("/api/profile/avatar")
    }

    pub fn sites(&self) -> Reply<Sites> {
        self.get("/api/sites")
    }

    pub fn save_sites(&self, sites: &[Site]) -> Reply<Sites> {
        self.put("/api/sites", json!({ "sites": sites }))
    }

    pub fn test_site(&self, site: &Site) -> Reply<Tested> {
        self.post("/api/sites/test", json!(site))
    }

    pub fn jimaku_key_set(&self) -> Reply<bool> {
        Ok(self.get::<KeySet>("/api/jimaku")?.set)
    }

    pub fn set_jimaku_key(&self, key: &str) -> Reply<bool> {
        Ok(self.within(60).post::<KeySet>("/api/jimaku/key", json!({ "key": key }))?.set)
    }
}
