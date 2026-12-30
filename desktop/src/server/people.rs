use super::shows::{ListStatus, Voice};
use super::{Answer, Client, Reply};

shapes! {
    Shown {
        mal_id: i64,
        id: i64,
        title: String,
        image: String,
        year: i64,
        status: Option<ListStatus>,
    }

    Face { id: i64, name: String, native: String, image: String, favorites: i64 }

    Played { character: Face, role: String, shows: Vec<Shown> }

    Work { show: Shown, positions: Vec<String> }

    Person {
        id: i64,
        name: String,
        native: String,
        image: String,
        about: String,
        birthday: String,
        favorites: i64,
        characters: Vec<Played>,
        work: Vec<Work>,
    }

    Appearance { role: String, show: Shown }

    CharacterPage {
        id: i64,
        name: String,
        native: String,
        image: String,
        about: String,
        favorites: i64,
        appearances: Vec<Appearance>,
        voices: Vec<Voice>,
    }
}

impl Client {
    pub fn person(&self, id: i64) -> Reply<Answer<Person>> {
        self.within(60).look(format!("/api/person/{id}"))
    }

    pub fn character(&self, id: i64) -> Reply<Answer<CharacterPage>> {
        self.within(60).look(format!("/api/character/{id}"))
    }
}
