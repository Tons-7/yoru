use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::json;

use super::shows::Done;
use super::{Client, Raw, Reply, Route};

words! {
    Approval { Never = "off", Once = "once", Always = "always" }

    DeviceStatus {
        Pending = "pending",
        Approved = "approved",
        Denied = "denied",
        Lapsed = "lapsed",
        Full = "full",
    }

    HttpsState { Off = "off", Working = "working", Ready = "ready", Error = "error" }

    PairState { Waiting = "waiting", Approved = "approved", Expired = "expired" }
}

shapes! {
    Proxy { seen: i64, client: String, site: String }

    Access {
        listening: String,
        reachable: bool,
        token: String,
        urls: Vec<String>,
        can_switch: bool,
        host: bool,
        approval: bool,
        away: bool,
        problem: String,
        proxy: Option<Proxy>,
    }

    Switched { listening: String, reachable: bool, urls: Vec<String> }

    Me { status: DeviceStatus, name: String }

    Device {
        id: String,
        name: String,
        addr: String,
        status: DeviceStatus,
        requested_at: i64,
        decided_at: i64,
        seen_at: i64,
    }

    Devices { mode: Approval, devices: Vec<Device>, idle_minutes: i64 }

    Rotated { token: String, urls: Vec<String> }

    Https {
        domain: String,
        state: HttpsState,
        problem: String,
        expires: i64,
        ip: String,
        at_home: Option<bool>,
        home_answer: String,
        own: String,
    }

    Network { name: String, interface: String, category: String }

    Rule {
        name: String,
        action: String,
        profiles: String,
        enabled: bool,
        local_port: String,
        protocol: String,
        program: String,
    }

    FirewallProfile { name: String, enabled: bool, inbound: String }

    FirewallStatus {
        supported: bool,
        networks: Vec<Network>,
        port: i64,
        port_rule: Option<Rule>,
        program: Vec<Rule>,
        firewall: String,
        hint: String,
        command: String,
        profiles: Vec<FirewallProfile>,
    }

    Firewall {
        status: FirewallStatus,
        reachable: bool,
        blocked: bool,
        public: bool,
        addresses: Vec<String>,
    }

    PeersFirewall { status: FirewallStatus, port: i64, using: i64, allowed: bool, blocked: bool }

    Adapter { name: String, addresses: Vec<String>, vpn: bool }

    AdapterUsed { adapter: String, address: String, waiting: bool, port: i64 }

    Adapters { adapters: Vec<Adapter>, network: AdapterUsed }
}

impl Client {
    pub fn access(&self) -> Reply<Access> {
        self.get("/api/access")
    }

    pub fn access_code_picture(&self, link: &str) -> Reply<Raw> {
        self.raw(Route::to("/api/access/qr.svg").text("url", link).as_ref())
    }

    pub fn set_reachable(&self, on: bool) -> Reply<Switched> {
        self.post("/api/access/network", json!({ "lan": on }))
    }

    pub fn my_access(&self) -> Reply<Me> {
        self.within(10).once().get("/api/access/me")
    }

    pub fn devices(&self) -> Reply<Devices> {
        self.get("/api/access/devices")
    }

    pub fn decide_device(&self, id: &str, allow: bool) -> Reply<()> {
        let status = if allow { DeviceStatus::Approved } else { DeviceStatus::Denied };
        self.post::<Done>(format!("/api/access/devices/{id}"), json!({ "status": status })).map(|_| ())
    }

    pub fn remove_device(&self, id: &str) -> Reply<()> {
        self.delete::<Done>(format!("/api/access/devices/{id}")).map(|_| ())
    }

    pub fn set_approval(&self, mode: Approval) -> Reply<()> {
        self.post::<Done>("/api/access/approval", json!({ "mode": mode })).map(|_| ())
    }

    pub fn push_key(&self) -> Reply<String> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Told {
            public_key: String,
        }
        self.get::<Told>("/api/push").map(|told| told.public_key)
    }

    pub fn push_to(&self, endpoint: &str, point: &str, auth: &str) -> Reply<()> {
        let keys = json!({ "p256dh": point, "auth": auth });
        self.post::<Done>("/api/push/subscribe", json!({ "endpoint": endpoint, "keys": keys })).map(|_| ())
    }

    pub fn change_link(&self) -> Reply<Rotated> {
        self.poke("/api/access/rotate")
    }

    pub fn pair_device(&self, code: &str) -> Reply<String> {
        #[derive(Deserialize)]
        struct Told {
            #[serde(default)]
            paired: String,
        }
        Ok(self.post::<Told>("/api/pair", json!({ "code": code }))?.paired)
    }

    pub fn https(&self) -> Reply<Https> {
        self.get("/api/access/https")
    }

    pub fn set_https(&self, domain: &str, token: &str) -> Reply<Https> {
        self.within(120).post("/api/access/https", json!({ "domain": domain, "token": token }))
    }

    pub fn check_https(&self) -> Reply<Https> {
        self.within(60).poke("/api/access/https/check")
    }

    pub fn firewall(&self) -> Reply<Firewall> {
        self.within(60).get("/api/access/firewall")
    }

    pub fn allow_through_firewall(&self, also_public: bool) -> Reply<Firewall> {
        self.within(300).post("/api/access/firewall", json!({ "public": also_public }))
    }

    pub fn open_network_settings(&self) -> Reply<()> {
        self.poke::<Done>("/api/access/network-settings").map(|_| ())
    }

    pub fn peers_firewall(&self) -> Reply<PeersFirewall> {
        self.within(60).get("/api/torrent/firewall")
    }

    pub fn allow_peers(&self) -> Reply<PeersFirewall> {
        self.within(300).poke("/api/torrent/firewall")
    }

    pub fn adapters(&self) -> Reply<Adapters> {
        self.get("/api/network")
    }

    pub fn every_setting(&self) -> Reply<BTreeMap<String, String>> {
        self.get("/api/settings")
    }
}
