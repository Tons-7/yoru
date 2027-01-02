use std::collections::BTreeMap;

use serde_json::json;

use super::shows::Done;
use super::{Client, Reply};

words! {
    Way { Take = "take", Give = "give" }

    CarryStage {
        Asking = "asking",
        Waiting = "waiting",
        Coming = "coming",
        Ready = "ready",
        Sent = "sent",
        Failed = "failed",
    }

    Part {
        Sites = "sites",
        AniList = "anilist",
        Profile = "profile",
        Jimaku = "jimaku",
        Choices = "choices",
        List = "list",
    }
}

shapes! {
    CarriedPart {
        id: Part,
        count: i64,
        name: String,
        replaces: String,
        goes: String,
        goes_mal: String,
        same: bool,
        account: bool,
        on: bool,
    }

    Carry {
        stage: CarryStage,
        way: Way,
        code: String,
        problem: String,
        from: String,
        parts: Vec<CarriedPart>,
    }

    Applied { failed: BTreeMap<Part, String> }
}

impl Client {
    pub fn carry(&self) -> Reply<Carry> {
        self.within(10).once().get("/api/carry")
    }

    pub fn begin_carry(&self, base: &str, way: Way) -> Reply<Carry> {
        self.within(10).post("/api/carry", json!({ "base": base, "way": way }))
    }

    pub fn end_carry(&self) -> Reply<()> {
        self.within(10).delete::<Done>("/api/carry").map(|_| ())
    }

    pub fn apply_carry(&self, parts: &[Part]) -> Reply<Applied> {
        self.within(90).post("/api/carry/apply", json!({ "parts": parts }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setup_on_its_way_is_read() {
        let told = r#"{"stage":"ready","way":"take","code":"","problem":"","from":"Windows PC","parts":[
            {"id":"sites","count":2,"on":true},
            {"id":"anilist","name":"mika","replaces":"rin","on":false},
            {"id":"list","count":40,"account":true,"on":false},
            {"id":"later","on":true}]}"#;
        let carry: Carry = serde_json::from_str(told).unwrap();
        assert_eq!((carry.stage, carry.way), (CarryStage::Ready, Way::Take));
        let ids: Vec<Part> = carry.parts.iter().map(|part| part.id).collect();
        assert_eq!(ids, [Part::Sites, Part::AniList, Part::List, Part::Other]);
        assert_eq!((carry.parts[1].replaces.as_str(), carry.parts[2].account), ("rin", true));
        let nothing: Carry = serde_json::from_str(r#"{"stage":"","way":"","code":""}"#).unwrap();
        assert_eq!((nothing.stage, nothing.way), (CarryStage::Other, Way::Other));
    }

    #[test]
    fn what_did_not_copy_is_read_by_its_part() {
        let applied: Applied = serde_json::from_str(r#"{"failed":{"anilist":"Try again."}}"#).unwrap();
        assert_eq!(applied.failed.get(&Part::AniList).map(String::as_str), Some("Try again."));
        assert!(serde_json::from_str::<Applied>(r#"{"failed":{}}"#).unwrap().failed.is_empty());
        assert_eq!(json!({ "parts": [Part::Sites, Part::List] }).to_string(), r#"{"parts":["sites","list"]}"#);
    }
}
