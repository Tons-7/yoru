use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use super::av::{Kind, Track};

const TAGS: [&[&str]; 14] = [
    &["en", "eng", "english"],
    &["es", "spa", "spanish", "es-419", "es-es"],
    &["pt", "por", "portuguese", "pt-br"],
    &["fr", "fre", "fra", "french"],
    &["de", "ger", "deu", "german"],
    &["it", "ita", "italian"],
    &["ru", "rus", "russian"],
    &["ar", "ara", "arabic"],
    &["zh", "chi", "zho", "chinese"],
    &["ko", "kor", "korean"],
    &["id", "ind", "indonesian"],
    &["vi", "vie", "vietnamese"],
    &["th", "tha", "thai"],
    &["ja", "jpn", "jap", "japanese"],
];

const SIGNS: &[&str] = &["sign", "signs", "song", "songs", "s&s", "forced"];
const FULL: &[&str] = &["full", "dialog", "dialogue", "complete"];
const TELLING: &[&str] = &["commentary", "sdh"];
const TITLE_MOST: usize = 60;
const COMMENTS: &[&str] = &["comment", "commentary", "commentaries", "commentator"];
const PICTURES: &[&str] = &["hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle", "xsub"];
const UNREADABLE: &[&str] = &["", "none", "unknown_codec", "hdmv_text_subtitle", "ttml"];

static NAMES: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| codes(LANGUAGES));
static PLACES: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| codes(REGIONS));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WithDub {
    Signs,
    Off,
    Same,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Voice {
    Sub,
    Dub,
    Either,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub languages: Vec<String>,
    pub with_dub: WithDub,
    pub voice: Voice,
}

struct Line<'a> {
    track: &'a Track,
    language: String,
    signs: bool,
}

impl Line<'_> {
    fn rank(&self) -> (bool, bool) {
        (self.signs, !self.track.default)
    }
}

fn codes(table: &'static str) -> HashMap<&'static str, &'static str> {
    let mut found = HashMap::new();
    for entry in table.split('|') {
        if let Some((codes, name)) = entry.find(char::is_uppercase).map(|at| entry.split_at(at)) {
            found.extend(codes.split_whitespace().map(|code| (code, name)));
        }
    }
    found
}

pub(super) fn says(text: &str, words: &[&str]) -> bool {
    let text = text.as_bytes();
    let part = |at: Option<usize>| {
        at.and_then(|at| text.get(at)).is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
    };
    words.iter().any(|word| {
        text.windows(word.len()).enumerate().any(|(at, seen)| {
            seen.eq_ignore_ascii_case(word.as_bytes()) && !part(at.checked_sub(1)) && !part(Some(at + word.len()))
        })
    })
}

fn spelled(code: &str) -> Option<String> {
    let mut parts = code.split('-');
    let language = *NAMES.get(parts.next()?)?;
    let places = parts.map(|part| PLACES.get(part).copied()).collect::<Option<Vec<_>>>()?;
    match places[..] {
        [] => Some(language.to_owned()),
        [place] => {
            let own = DIALECTS.iter().find(|(of, at, _)| (*of, *at) == (language, place));
            Some(own.map_or_else(|| format!("{language} ({place})"), |(.., name)| (*name).to_owned()))
        }
        [script, place] => Some(format!("{language} ({script}, {place})")),
        _ => None,
    }
}

fn language_name(code: &str) -> Option<String> {
    let code = code.trim().to_lowercase();
    if code.is_empty() || code == "und" {
        return None;
    }
    Some(spelled(&code).unwrap_or_else(|| code.to_uppercase()))
}

fn spoken(track: &Track) -> String {
    let tag = track.language.trim().to_lowercase();
    if !tag.is_empty() && tag != "und" {
        return tag;
    }
    let title = track.title.to_lowercase();
    let mut words = title.split(|letter: char| !letter.is_ascii_lowercase()).filter(|word| word.len() >= 3);
    let named = words.find_map(|word| TAGS.iter().find(|tags| tags.contains(&word)));
    named.map_or_else(String::new, |tags| tags[0].to_owned())
}

fn means(code: &str, tag: &str) -> bool {
    match TAGS.iter().find(|tags| tags[0] == code) {
        Some(tags) => tags.contains(&tag),
        None => code == tag,
    }
}

fn speaks(language: &str, code: &str) -> bool {
    let main = language.split(['-', '_']).next().unwrap_or_default();
    means(code, language) || means(code, main)
}

fn readable(track: &Track) -> bool {
    track.kind == Kind::Subtitles && !UNREADABLE.contains(&track.codec.as_str())
}

fn signs_title(title: &str) -> bool {
    says(title, SIGNS) && !says(title, FULL)
}

fn ordinary(tracks: &[Track]) -> HashSet<Option<String>> {
    let plain = |track: &&Track| readable(track) && !track.forced && !signs_title(&track.title);
    tracks.iter().filter(plain).map(|track| language_name(&track.language)).collect()
}

fn signs_only(track: &Track, ordinary: &HashSet<Option<String>>) -> bool {
    let beside = || track.forced && !says(&track.title, FULL) && ordinary.contains(&language_name(&track.language));
    signs_title(&track.title) || beside()
}

fn lines(tracks: &[Track]) -> Vec<Line<'_>> {
    let ordinary = ordinary(tracks);
    let mut lines: Vec<_> = tracks
        .iter()
        .filter(|track| readable(track))
        .map(|track| Line { track, language: spoken(track), signs: signs_only(track, &ordinary) })
        .collect();
    lines.sort_by_key(|line| PICTURES.contains(&line.track.codec.as_str()));
    lines
}

fn best<'a>(lines: &'a [Line<'a>], languages: &[String]) -> Option<&'a Line<'a>> {
    let first = |code| lines.iter().filter(|line| speaks(&line.language, code)).min_by_key(|line| line.rank());
    languages.iter().find_map(|code| first(code)).or_else(|| lines.iter().min_by_key(|line| line.rank()))
}

fn is_english(text: &str) -> bool {
    ["en", "eng"].iter().any(|code| text.eq_ignore_ascii_case(code)) || says(text, &["english", "dub"])
}

fn is_japanese(text: &str) -> bool {
    ["ja", "jp", "jpn"].iter().any(|code| text.eq_ignore_ascii_case(code)) || says(text, &["japanese"])
}

pub fn sound(tracks: &[Track], voice: Voice) -> Option<i32> {
    let sounds = || tracks.iter().filter(|track| track.kind == Kind::Sound);
    let fitting = |fits: &dyn Fn(&Track) -> bool| {
        let all = || sounds().filter(|track| fits(track) && !says(&track.title, COMMENTS));
        all().find(|track| track.default).or_else(|| all().next())
    };
    let tagged = |fits: fn(&str) -> bool| {
        fitting(&|track| fits(&track.language)).or_else(|| fitting(&|track| fits(&track.title)))
    };
    let foreign = |track: &Track| !is_english(&track.language) && !is_english(&track.title);
    let wanted = match voice {
        Voice::Sub => tagged(is_japanese).or_else(|| fitting(&foreign)),
        Voice::Dub => tagged(is_english),
        Voice::Either => None,
    };
    let usual = || sounds().find(|track| track.default).or_else(|| sounds().next());
    wanted.or_else(usual).map(|track| track.index)
}

pub fn titles(tracks: &[Track], sound: Option<i32>, wanted: &Wanted) -> Option<i32> {
    let heard = tracks.iter().find(|track| track.kind == Kind::Sound && Some(track.index) == sound);
    let heard = heard.map_or_else(String::new, spoken);
    let understood = wanted.languages.iter().any(|code| means(code, &heard));
    let lines = lines(tracks);
    let line = match wanted.with_dub {
        WithDub::Off if understood => None,
        WithDub::Signs if understood => {
            let signs = |code| lines.iter().find(|line| line.signs && speaks(&line.language, code));
            wanted.languages.iter().find_map(|code| signs(code))
        }
        _ => best(&lines, &wanted.languages),
    };
    line.map(|line| line.track.index)
}

pub fn notice(tracks: &[Track], picked: Option<i32>, wanted: &Wanted) -> Option<String> {
    let track = tracks.iter().find(|track| track.kind == Kind::Subtitles && Some(track.index) == picked)?;
    let language = spoken(track);
    let first = wanted.languages.first().map_or("en", String::as_str);
    if language.is_empty() || speaks(&language, first) || wanted.languages.iter().any(|code| speaks(&language, code)) {
        return None;
    }
    let (missing, shown) = (language_name(first)?, language_name(&language)?);
    Some(format!("No {missing} subtitles in this release, showing {shown}"))
}

pub fn name(track: &Track, among: &[Track], number: usize) -> String {
    let title: &str = &track.title.trim().chars().take(TITLE_MOST).collect::<String>();
    let signs = if !says(title, SIGNS) && signs_only(track, &ordinary(among)) { " · signs only" } else { "" };
    let Some(language) = language_name(&track.language) else {
        return if title.is_empty() { format!("Track {number}{signs}") } else { format!("{title}{signs}") };
    };
    let shared = || {
        let same = |other: &&Track| readable(other) && language_name(&other.language).as_ref() == Some(&language);
        among.iter().filter(same).nth(1).is_some()
    };
    if !title.is_empty() && (says(title, SIGNS) || says(title, TELLING) || shared()) {
        return format!("{language} · {title}{signs}");
    }
    format!("{language}{signs}")
}

const DIALECTS: &[(&str, &str, &str)] = &[
    ("Chinese", "Simplified", "Simplified Chinese"),
    ("Chinese", "Traditional", "Traditional Chinese"),
    ("Dutch", "Belgium", "Flemish"),
    ("English", "Australia", "Australian English"),
    ("English", "Canada", "Canadian English"),
    ("English", "United Kingdom", "British English"),
    ("English", "United States", "American English"),
    ("French", "Canada", "Canadian French"),
    ("French", "Switzerland", "Swiss French"),
    ("German", "Austria", "Austrian German"),
    ("German", "Switzerland", "Swiss High German"),
    ("Low German", "Netherlands", "Low Saxon"),
    ("Persian", "Afghanistan", "Dari"),
    ("Portuguese", "Brazil", "Brazilian Portuguese"),
    ("Portuguese", "Portugal", "European Portuguese"),
    ("Romanian", "Moldova", "Moldavian"),
    ("Serbian", "Montenegro", "Montenegrin"),
    ("Spanish", "Latin America", "Latin American Spanish"),
    ("Spanish", "Mexico", "Mexican Spanish"),
    ("Spanish", "Spain", "European Spanish"),
    ("Swahili", "Congo - Kinshasa", "Congo Swahili"),
];

const LANGUAGES: &str = "\
    ab abk Abkhazian|ace Acehnese|ach Acoli|ada Adangme|ady Adyghe|aa aar Afar|afh Afrihili|af afr Afrikaans|\
    agq Aghem|ain Ainu|ak aka fat tw twi Akan|akk Akkadian|bss Akoose|akz Alabama|alb als sq sqi Albanian|ale Aleut|\
    arq Algerian Arabic|ase American Sign Language|am amh Amharic|egy Ancient Egyptian|grc Ancient Greek|anp Angika|\
    blo Anii|njo Ao Naga|ar ara arb Arabic|an arg Aragonese|arc Aramaic|aro Araona|arp Arapaho|arw Arawak|\
    arm hy hye Armenian|rup Aromanian|frp Arpitan|as asm Assamese|ast Asturian|asa Asu|atj Atikamekw|cch Atsam|\
    av ava Avaric|ae ave Avestan|awa Awadhi|ay aym ayr Aymara|az aze azj Azerbaijani|bfq Badaga|ksf Bafia|bfd Bafut|\
    bqi Bakhtiari|ban Balinese|bal bcc Baluchi|bam bm Bambara|bax Bamun|ben bn Bangla|bjn Banjar|bas Basaa|\
    ba bak Bashkir|baq eu eus Basque|bbc Batak Toba|bar Bavarian|bej Beja|be bel Belarusian|bem Bemba|bez Bena|\
    bew Betawi|bh bho bih Bhojpuri|bcl bik Bikol|bin Bini|bpy Bishnupriya|bi bis Bislama|byn Blin|zbl Blissymbols|\
    brx Bodo|bos bs Bosnian|brh Brahui|bra Braj|br bre Breton|bug Buginese|bg bul Bulgarian|bum Bulu|bua bxr Buriat|\
    bur my mya Burmese|cad Caddo|frc Cajun French|yue Cantonese|cps Capiznon|car Carib|crr pmk Carolina Algonquian|\
    ca cat Catalan|cay Cayuga|ceb Cebuano|tzm Central Atlas Tamazight|dtp ktr kzj kzt tdu Central Dusun|\
    ckb Central Kurdish|ojc Central Ojibwa|esu Central Yupik|shu Chadian Arabic|chg Chagatai|ccp Chakma|\
    ch cha Chamorro|ce che Chechen|chr Cherokee|chy Cheyenne|chb Chibcha|cic Chickasaw|cgg Chiga|clc Chilcotin|\
    qug Chimborazo Highland Quichua|chi cmn zh zho Chinese|chn Chinook Jargon|chp Chipewyan|cho Choctaw|\
    chu cu Church Slavic|chk Chuukese|chv cv Chuvash|nwc Classical Newari|syc Classical Syriac|ksh Colognian|\
    swb Comorian|swc Congo Swahili|cop Coptic|cor kw Cornish|co cos Corsican|cr cre cwd Cree|crh Crimean Tatar|\
    hr hrv scr Croatian|ces cs cze Czech|dak Dakota|da dan Danish|dar Dargwa|drw prs tnf Dari|dzg Dazaga|\
    del umu Delaware|dik din Dinka|div dv Divehi|dgo doi Dogri|dgr Dogrib|dua Duala|dut nl nld Dutch|dyu Dyula|\
    adp dz dzo Dzongkha|frs Eastern Frisian|efi Efik|arz Egyptian Arabic|eka Ekajuk|elx Elamite|ebu Embu|egl Emilian|\
    en eng English|myv Erzya|eo epo Esperanto|ekk est et Estonian|ee Ewe|ewo Ewondo|ext Extremaduran|fan Fang|\
    fao fo Faroese|hif Fiji Hindi|fij fj Fijian|fil tgl tl Filipino|fi fin Finnish|gur Frafra|fr fra fre French|\
    fur Friulian|ff fuc ful Fula|gaa Ga|gag Gagauz|gl glg Galician|gan Gan Chinese|lg lug Ganda|gay Gayo|\
    gba gya Gbaya|gez Geez|geo ka kat Georgian|de deu ger German|aln Gheg Albanian|bbj Ghomala|glk Gilaki|\
    gil Gilbertese|gno gon Gondi|gor Gorontalo|got Gothic|gbo grb Grebo|el ell gre Greek|gn grn gug Guarani|\
    gu guj prp Gujarati|guz Gusii|gwi Gwichʼin|hai hdn Haida|hat ht Haitian Creole|hak Hakka Chinese|hur Halkomelem|\
    bgc Haryanvi|ha hau Hausa|haw Hawaiian|he heb iw Hebrew|her hz Herero|hil Hiligaynon|hi hin Hindi|\
    hmo ho Hiri Motu|hit Hittite|hea hmn Hmong|hnj Hmong Njua|hu hun Hungarian|hup Hupa|blg iba snb Iban|ibb Ibibio|\
    ice is isl Icelandic|io Ido|ibo ig Igbo|ilo Iloko|smn Inari Sami|id in ind Indonesian|izh Ingrian|inh Ingush|\
    moe Innu-aimun|ia ina Interlingua|ie ile Interlingue|ike iku iu Inuktitut|esk ik ipk Inupiaq|ga gle Irish|\
    it ita Italian|jam Jamaican Creole English|ja jpn Japanese|jav jaw jv jw Javanese|kaj Jju|dyo Jola-Fonyi|\
    aju jrb Judeo-Arabic|jpr Judeo-Persian|jut Jutish|kbd Kabardian|kea Kabuverdianu|kab Kabyle|kac Kachin|\
    kgp Kaingang|kkj Kako|kal kl Kalaallisut|kln spy Kalenjin|xal Kalmyk|kam Kamba|kbl Kanembu|xnr Kangri|\
    kan kn Kannada|kau knc kr Kanuri|kaa Kara-Kalpak|krc Karachay-Balkar|krl Karelian|kas ks Kashmiri|csb Kashubian|\
    kaw Kawi|kaz kk Kazakh|ken Kenyang|kha Khasi|khm km Khmer|kho Khotanese|khw Khowar|ki kik Kikuyu|\
    kmb smd Kimbundu|krj Kinaray-a|kin rw Kinyarwanda|kiu Kirmanjki|tlh Klingon|bkm Kom|kom kpv kv Komi|\
    koi Komi-Permyak|kg kng kon Kongo|gom kok Konkani|ko kor Korean|kfo Koro|kos Kosraean|avk Kotava|\
    khq Koyra Chiini|ses Koyraboro Senni|kpe xpe Kpelle|kri Krio|kj kua Kuanyama|kum Kumyk|kmr ku kur Kurdish|\
    kru kxl Kurukh|kut Kutenai|kxv Kuvi|kwk Kwakʼwala|nmg Kwasio|kir ky Kyrgyz|quc Kʼicheʼ|lad Ladino|lkt Lakota|\
    lam Lamba|lag Langi|lo Lao|ltg Latgalian|la lat Latin|lav lv lvs Latvian|lzz Laz|lez Lezghian|lij Ligurian|\
    lil Lillooet|li lim Limburgish|lin ln Lingala|lfn Lingua Franca Nova|lzh Literary Chinese|lit lt Lithuanian|\
    liv Livonian|jbo Lojban|lmo Lombard|lou Louisiana Creole|nds Low German|sli Lower Silesian|dsb Lower Sorbian|\
    loz Lozi|lu lub Luba-Katanga|lua Luba-Lulua|lui Luiseno|smj Lule Sami|lun Lunda|lb ltz Luxembourgish|\
    bxk luy Luyia|mde Maba|mac mk mkd Macedonian|jmc Machame|mad Madurese|maf Mafa|mag Magahi|vmf Main-Franconian|\
    mai Maithili|mak Makasar|vmw Makhuwa|mgh Makhuwa-Meetto|kde Makonde|mg mlg plt Malagasy|may ms msa zsm Malay|\
    mal ml Malayalam|pqm Maliseet-Passamaquoddy|mlt mt Maltese|mnc Manchu|mdr Mandar|emk man Mandingo|mni Manipuri|\
    glv gv Manx|arn Mapuche|mar mr Marathi|chm mhr Mari|mah mh Marshallese|dhd mwr Marwari|mas Masai|mzn Mazanderani|\
    byv Medumba|men Mende|mwv Mentawai|mer Meru|mgo Metaʼ|mic Mi'kmaw|crg Michif|dum Middle Dutch|enm Middle English|\
    frm Middle French|gmh Middle High German|mga Middle Irish|nan Min Nan Chinese|min Minangkabau|xmf Mingrelian|\
    mwl Mirandese|lus Mizo|moh Mohawk|mdf Moksha|lol Mongo|drh khk mn mon Mongolian|cnr Montenegrin|crm Moose Cree|\
    mfe Morisyen|ary Moroccan Arabic|mos Mossi|mul Multiple languages|mua Mundang|mus Muscogee|ttt Muslim Tat|\
    mye Myene|mao mi mri Māori|ars Najdi Arabic|naq Nama|na nau Nauru|nav nv Navajo|ndo ng Ndonga|nap Neapolitan|\
    ne nep npi Nepali|new Newari|sba Ngambay|nnh Ngiemboon|jgo Ngomba|yrl Nheengatu|nia Nias|pcm Nigerian Pidgin|\
    niu Niuean|zxx No linguistic content|nog Nogai|nd nde North Ndebele|crl Northern East Cree|frr Northern Frisian|\
    lrc Northern Luri|se sme Northern Sami|nso Northern Sotho|ttm Northern Tutchone|ojb Northwestern Ojibwa|\
    no nor Norwegian|nb nob Norwegian Bokmål|nn nno Norwegian Nynorsk|nov Novial|nus Nuer|nym Nyamwezi|ny nya Nyanja|\
    nyn Nyankole|tog Nyasa Tonga|nyo Nyoro|nzi Nzima|nqo N’Ko|ann Obolo|oc oci Occitan|or ori ory Odia|ojs Oji-Cree|\
    oj ojg oji Ojibwa|oka Okanagan|ang Old English|fro Old French|goh Old High German|sga Old Irish|non Old Norse|\
    peo Old Persian|pro Old Provençal|gaz om orm Oromo|osa Osage|os oss Ossetic|ota Ottoman Turkish|pal Pahlavi|\
    pfl Palatine German|pau Palauan|pi pli Pali|pam Pampanga|pag Pangasinan|pap Papiamento|pbu ps pus Pashto|\
    pdc Pennsylvania German|fa fas per pes Persian|phn Phoenician|pcd Picard|pms Piedmontese|pis Pijin|\
    crk Plains Cree|pdt Plautdietsch|pon Pohnpeian|pl pol Polish|pnt Pontic|por pt Portuguese|prg Prussian|\
    pa pan Punjabi|qu que quz Quechua|kek Qʼeqchiʼ|mup raj Rajasthani|rap Rapanui|rar Rarotongan|rif Riffian|\
    rhg Rohingya|rgn Romagnol|mo mol ro ron rum Romanian|rm roh Romansh|rmy rom Romany|rof Rombo|rtm Rotuman|\
    rug Roviana|rn run Rundi|ru rus Russian|rue Rusyn|rwk Rwa|lsm Saamia|ssy Saho|sam Samaritan Aramaic|saq Samburu|\
    sm smo Samoan|sgs Samogitian|sad Sandawe|sag sg Sango|sbp Sangu|cls sa san Sanskrit|sat Santali|\
    sc src srd Sardinian|sas Sasak|sdc Sassarese Sardinian|stq Saterland Frisian|sco Scots|gd gla Scottish Gaelic|\
    sly Selayar|sel Selkup|seh Sena|see Seneca|scc sr srp Serbian|hbs sh Serbian (Latin)|srr Serer|sei Seri|\
    crs Seselwa Creole French|ksb Shambala|shn Shan|sn sna Shona|ii iii Sichuan Yi|scn Sicilian|sid Sidamo|\
    bla Siksiká|szl Silesian|sd snd Sindhi|si sin Sinhala|sms Skolt Sami|den xsl Slave|sk slk slo Slovak|\
    sl slv Slovenian|xog Soga|sog Sogdien|so som Somali|snk Soninke|saz Sourashtra|nbl nr South Ndebele|\
    alt Southern Altai|crj Southern East Cree|hax Southern Haida|sdh Southern Kurdish|slh Southern Lushootseed|\
    sma Southern Sami|sot st Southern Sotho|tce Southern Tutchone|es spa Spanish|srn Sranan Tongo|\
    zgh Standard Moroccan Tamazight|str Straits Salish|suk Sukuma|sux Sumerian|su sun Sundanese|sus Susu|\
    sw swa swh Swahili|csw Swampy Cree|ss ssw Swati|sv swe Swedish|gsw Swiss German|cld syr Syriac|shi Tachelhit|\
    tgx Tagish|tah ty Tahitian|tht Tahltan|blt Tai Dam|dav Taita|tg tgk Tajik|tly Talysh|tmh ttq Tamashek|\
    ta tam Tamil|trv Taroko|twq Tasawaq|tat tt Tatar|te tel Telugu|ter Tereno|teo Teso|tet Tetum|th tha Thai|\
    bo bod tib Tibetan|tig Tigre|ti tir Tigrinya|tem Timne|tli Tlingit|tpi Tok Pisin|tkl Tokelauan|tok Toki Pona|\
    to ton Tongan|fit Tornedalen Finnish|trw Torwali|tkr Tsakhur|tsd Tsakonian|tsi Tsimshian|ts tso Tsonga|\
    tn tsn Tswana|tcy Tulu|tum Tumbuka|aeb ajt Tunisian Arabic|tr tur Turkish|tk tuk Turkmen|tru Turoyo|tvl Tuvalu|\
    tyv Tuvinian|kcg Tyap|udm Udmurt|uga Ugaritic|uk ukr Ukrainian|umb Umbundu|hsb Upper Sorbian|ur urd Urdu|\
    ug uig Uyghur|uz uzb uzn Uzbek|ve ven Venda|vec Venetian|vep Veps|vi vie Vietnamese|vo vol Volapük|vot Votic|\
    vun Vunjo|vro Võro|wa wln Walloon|wae Walser|war Waray|wbp Warlpiri|was Washo|guc Wayuu|cy cym wel Welsh|\
    vls West Flemish|bgn Western Balochi|ikt Western Canadian Inuktitut|fry fy Western Frisian|mrj Western Mari|\
    ojw Western Ojibwa|lah pnb Western Panjabi|wal Wolaytta|wo wol Wolof|wuu Wu Chinese|xh xho Xhosa|\
    hsn Xiang Chinese|sah Yakut|yav Yangben|yap Yapese|ybb Yemba|ji ydd yi yid Yiddish|yo yor Yoruba|zai zap Zapotec|\
    dje Zarma|diq zza Zaza|zea Zeelandic|zen Zenaga|za zha zyb Zhuang|gbz Zoroastrian Dari|zu zul Zulu|zun Zuni";

const REGIONS: &str = "\
    ad Andorra|ae United Arab Emirates|af Afghanistan|ag Antigua & Barbuda|ai Anguilla|al Albania|am Armenia|\
    an Curaçao|ao Angola|aq Antarctica|ar Argentina|as American Samoa|at Austria|au Australia|aw Aruba|\
    ax Åland Islands|az Azerbaijan|ba Bosnia & Herzegovina|bb Barbados|bd Bangladesh|be Belgium|bf Burkina Faso|\
    bg Bulgaria|bh Bahrain|bi Burundi|bj Benin|bl St. Barthélemy|bm Bermuda|bn Brunei|bo Bolivia|\
    bq Caribbean Netherlands|br Brazil|bs Bahamas|bt Bhutan|bv Bouvet Island|bw Botswana|by Belarus|bz Belize|\
    ca Canada|cc Cocos [Keeling] Islands|cd Congo - Kinshasa|cf Central African Republic|cg Congo - Brazzaville|\
    ch Switzerland|ci Côte d’Ivoire|ck Cook Islands|cl Chile|cm Cameroon|cn China|co Colombia|cr Costa Rica|cu Cuba|\
    cv Cape Verde|cw Curaçao|cx Christmas Island|cy Cyprus|cz Czechia|de Germany|dj Djibouti|dk Denmark|dm Dominica|\
    do Dominican Republic|dz Algeria|ec Ecuador|ee Estonia|eg Egypt|eh Western Sahara|er Eritrea|es Spain|\
    et Ethiopia|fi Finland|fj Fiji|fk Falkland Islands|fm Micronesia|fo Faroe Islands|fr France|ga Gabon|\
    gb United Kingdom|gd Grenada|ge Georgia|gf French Guiana|gg Guernsey|gh Ghana|gi Gibraltar|gl Greenland|\
    gm Gambia|gn Guinea|gp Guadeloupe|gq Equatorial Guinea|gr Greece|gs South Georgia & South Sandwich Islands|\
    gt Guatemala|gu Guam|gw Guinea-Bissau|gy Guyana|hk Hong Kong SAR China|hm Heard & McDonald Islands|hn Honduras|\
    hr Croatia|ht Haiti|hu Hungary|id Indonesia|ie Ireland|il Israel|im Isle of Man|in India|\
    io British Indian Ocean Territory|iq Iraq|ir Iran|is Iceland|it Italy|je Jersey|jm Jamaica|jo Jordan|jp Japan|\
    ke Kenya|kg Kyrgyzstan|kh Cambodia|ki Kiribati|km Comoros|kn St. Kitts & Nevis|kp North Korea|kr South Korea|\
    kw Kuwait|ky Cayman Islands|kz Kazakhstan|la Laos|lb Lebanon|lc St. Lucia|li Liechtenstein|lk Sri Lanka|\
    lr Liberia|ls Lesotho|lt Lithuania|lu Luxembourg|lv Latvia|ly Libya|ma Morocco|mc Monaco|md Moldova|\
    me Montenegro|mf St. Martin|mg Madagascar|mh Marshall Islands|mk North Macedonia|ml Mali|mm Myanmar [Burma]|\
    mn Mongolia|mo Macao SAR China|mp Northern Mariana Islands|mq Martinique|mr Mauritania|ms Montserrat|mt Malta|\
    mu Mauritius|mv Maldives|mw Malawi|mx Mexico|my Malaysia|mz Mozambique|na Namibia|nc New Caledonia|ne Niger|\
    nf Norfolk Island|ng Nigeria|ni Nicaragua|nl Netherlands|no Norway|np Nepal|nr Nauru|nu Niue|nz New Zealand|\
    om Oman|pa Panama|pe Peru|pf French Polynesia|pg Papua New Guinea|ph Philippines|pk Pakistan|pl Poland|\
    pm St. Pierre & Miquelon|pn Pitcairn Islands|pr Puerto Rico|ps Palestinian Territories|pt Portugal|pw Palau|\
    py Paraguay|qa Qatar|re Réunion|ro Romania|rs Serbia|ru Russia|rw Rwanda|sa Saudi Arabia|sb Solomon Islands|\
    sc Seychelles|sd Sudan|se Sweden|sg Singapore|sh St. Helena|si Slovenia|sj Svalbard & Jan Mayen|sk Slovakia|\
    sl Sierra Leone|sm San Marino|sn Senegal|so Somalia|sr Suriname|ss South Sudan|st São Tomé & Príncipe|\
    sv El Salvador|sx Sint Maarten|sy Syria|sz Eswatini|tc Turks & Caicos Islands|td Chad|\
    tf French Southern Territories|tg Togo|th Thailand|tj Tajikistan|tk Tokelau|tl Timor-Leste|tm Turkmenistan|\
    tn Tunisia|to Tonga|tr Türkiye|tt Trinidad & Tobago|tv Tuvalu|tw Taiwan|tz Tanzania|ua Ukraine|ug Uganda|\
    uk United Kingdom|um U.S. Outlying Islands|us United States|uy Uruguay|uz Uzbekistan|va Vatican City|\
    vc St. Vincent & Grenadines|ve Venezuela|vg British Virgin Islands|vi U.S. Virgin Islands|vn Vietnam|vu Vanuatu|\
    wf Wallis & Futuna|ws Samoa|xk Kosovo|ye Yemen|yt Mayotte|za South Africa|zm Zambia|zw Zimbabwe|\
    419 Latin America|arab Arabic|cyrl Cyrillic|hans Simplified|hant Traditional|latn Latin";

#[cfg(test)]
mod tests {
    use super::*;

    fn track(index: i32, kind: Kind, codec: &str, language: &str, title: &str) -> Track {
        Track {
            index,
            kind,
            size: (0, 0),
            channels: 0,
            default: false,
            forced: false,
            rate: 0.,
            codec: codec.into(),
            language: language.into(),
            title: title.into(),
        }
    }

    fn text(index: i32, language: &str, title: &str) -> Track {
        track(index, Kind::Subtitles, "ass", language, title)
    }

    fn sound(language: &str) -> Track {
        track(1, Kind::Sound, "aac", language, "")
    }

    fn wanted(languages: &[&str], with_dub: WithDub) -> Wanted {
        let languages = languages.iter().map(|code| code.to_string()).collect();
        Wanted { languages, with_dub, voice: Voice::Either }
    }

    fn picks(tracks: &[(&str, &str, bool)], voice: Voice) -> Option<i32> {
        let made = tracks.iter().zip(5..).map(|((language, title, default), index)| Track {
            default: *default,
            ..track(index, Kind::Sound, "aac", language, title)
        });
        let film = Track { default: true, ..track(0, Kind::Video, "h264", "eng", "English") };
        let all: Vec<Track> = std::iter::once(film).chain(made).collect();
        super::sound(&all, voice).map(|index| index - 5)
    }

    #[test]
    fn sound_follows_the_preference() {
        let dual = [("jpn", "Japanese", true), ("eng", "English Dub", false)];
        assert_eq!(picks(&dual, Voice::Dub), Some(1));
        assert_eq!(picks(&dual, Voice::Sub), Some(0));
        assert_eq!(picks(&dual, Voice::Either), Some(0));
        assert_eq!(picks(&[("", "Japanese 2.0", false), ("", "English 5.1", false)], Voice::Dub), Some(1));
        assert_eq!(picks(&[("jpn", "", false), ("jpn", "", true)], Voice::Dub), Some(1));
        assert_eq!(picks(&[("", "", false)], Voice::Dub), Some(0));
        assert_eq!(picks(&[], Voice::Sub), None);
    }

    #[test]
    fn an_english_default_gives_way_to_japanese() {
        let dual = [("eng", "", true), ("jpn", "", false)];
        let picked = [Voice::Sub, Voice::Dub, Voice::Either].map(|voice| picks(&dual, voice));
        assert_eq!(picked, [Some(1), Some(0), Some(0)]);
    }

    #[test]
    fn sound_skips_commentary_and_other_dubs() {
        for (name, tracks, sub, dub) in [
            (
                "commentary first",
                &[
                    ("jpn", "Commentary", false),
                    ("jpn", "", false),
                    ("eng", "Cast commentary", false),
                    ("eng", "", false),
                ][..],
                1,
                3,
            ),
            ("the default one", &[("jpn", "2.0", false), ("jpn", "5.1", true), ("eng", "", false)], 1, 2),
            ("a Chinese show", &[("eng", "", true), ("chi", "", false)], 1, 0),
            ("only English", &[("eng", "", false), ("eng", "English 5.1", true)], 1, 1),
            ("English comments", &[("jpn", "", true), ("eng", "Commentary", false)], 0, 0),
        ] {
            assert_eq!(picks(tracks, Voice::Sub), Some(sub), "{name}");
            assert_eq!(picks(tracks, Voice::Dub), Some(dub), "{name}");
        }
    }

    #[test]
    fn subtitles_follow_the_sound_really_chosen() {
        let mut tracks = release("eng");
        tracks[0].default = true;
        tracks.push(track(9, Kind::Sound, "aac", "jpn", ""));
        let wanted = wanted(&["en"], WithDub::Signs);
        assert_eq!(titles(&tracks, super::sound(&tracks, Voice::Dub), &wanted), Some(2));
        assert_eq!(titles(&tracks, super::sound(&tracks, Voice::Sub), &wanted), Some(3));
    }

    fn release(audio: &str) -> Vec<Track> {
        let signs = Track { default: true, ..text(2, "eng", "Signs & Songs") };
        vec![sound(audio), signs, text(3, "eng", "Full subtitles"), text(4, "spa", "Spanish")]
    }

    #[test]
    fn opens_like_the_web_player() {
        for (audio, languages, with_dub, track) in [
            ("jpn", &["en"][..], WithDub::Signs, Some(3)),
            ("jpn", &["es", "en"], WithDub::Signs, Some(4)),
            ("jpn", &["en"], WithDub::Off, Some(3)),
            ("eng", &["en"], WithDub::Signs, Some(2)),
            ("eng", &["en"], WithDub::Off, None),
            ("eng", &["en"], WithDub::Same, Some(3)),
            ("ger", &["en"], WithDub::Off, Some(3)),
            ("eng", &["es"], WithDub::Signs, Some(4)),
        ] {
            let wanted = wanted(languages, with_dub);
            assert_eq!(titles(&release(audio), Some(1), &wanted), track, "{audio} {wanted:?}");
        }
    }

    #[test]
    fn a_dub_without_a_signs_track_shows_none() {
        let tracks = [sound("eng"), text(2, "eng", "Full")];
        assert_eq!(titles(&tracks, Some(1), &wanted(&["en"], WithDub::Signs)), None);
        assert_eq!(titles(&tracks, None, &wanted(&["en"], WithDub::Signs)), Some(2));
        assert_eq!(titles(&[], None, &wanted(&["en"], WithDub::Same)), None);
    }

    #[test]
    fn a_forced_track_is_signs_only_beside_an_ordinary_one() {
        let forced = Track { forced: true, default: true, ..text(2, "eng", "") };
        let both = [forced.clone(), text(3, "en", "")];
        assert_eq!(titles(&both, None, &wanted(&["en"], WithDub::Signs)), Some(3));
        assert_eq!(name(&both[0], &both, 1), "English · signs only");
        assert_eq!(titles(&both[..1], None, &wanted(&["en"], WithDub::Signs)), Some(2));
        assert_eq!(name(&forced, &both[..1], 1), "English");
    }

    #[test]
    fn text_goes_before_pictures_unless_the_pictures_are_the_default() {
        let pictures = track(2, Kind::Subtitles, "hdmv_pgs_subtitle", "eng", "");
        let wanted = wanted(&["en"], WithDub::Signs);
        assert_eq!(titles(&[pictures.clone(), text(3, "eng", "")], None, &wanted), Some(3));
        let first = Track { default: true, ..pictures };
        assert_eq!(titles(&[first, text(3, "eng", "")], None, &wanted), Some(2));
    }

    #[test]
    fn unreadable_tracks_are_never_opened() {
        let wanted = wanted(&["en"], WithDub::Signs);
        for codec in UNREADABLE {
            let unknown = Track { default: true, ..track(2, Kind::Subtitles, codec, "eng", "") };
            assert_eq!(titles(&[unknown.clone(), text(3, "spa", "")], None, &wanted), Some(3), "{codec}");
            assert_eq!(titles(&[unknown], None, &wanted), None, "{codec}");
        }
    }

    #[test]
    fn an_untagged_track_is_known_by_its_title() {
        let tracks = [text(2, "und", "CR_Spanish"), text(3, "", "[Group] ENGLISH (Dialogue)")];
        assert_eq!(titles(&tracks, None, &wanted(&["en"], WithDub::Signs)), Some(3));
        assert_eq!(notice(&tracks, Some(2), &wanted(&["en"], WithDub::Signs)).as_deref(), Some(SPANISH));
    }

    const SPANISH: &str = "No English subtitles in this release, showing Spanish";

    #[test]
    fn another_language_is_said() {
        let tracks =
            [sound("jpn"), text(2, "spa", ""), text(3, "pt-BR", ""), text(4, "", "Styled"), text(5, "en-US", "")];
        let english = wanted(&["en"], WithDub::Signs);
        assert_eq!(notice(&tracks, Some(2), &english).as_deref(), Some(SPANISH));
        assert_eq!(notice(&tracks, Some(2), &wanted(&[], WithDub::Signs)).as_deref(), Some(SPANISH));
        assert_eq!(
            notice(&tracks, Some(3), &wanted(&["fr", "en"], WithDub::Signs)).as_deref(),
            Some("No French subtitles in this release, showing Brazilian Portuguese")
        );
        for quiet in [None, Some(1), Some(4), Some(5), Some(9)] {
            assert_eq!(notice(&tracks, quiet, &english), None, "{quiet:?}");
        }
        assert_eq!(notice(&tracks, Some(2), &wanted(&["en", "es"], WithDub::Signs)), None);
    }

    #[test]
    fn labels_say_what_tells_tracks_apart() {
        let tracks = [
            text(2, "eng", "Full Subtitles"),
            text(3, "eng", "Signs/Songs"),
            text(4, "ger", "CR"),
            text(5, "fre", "SDH"),
            text(6, "", ""),
            text(7, "und", "Fansub"),
            text(8, "ita", ""),
        ];
        let names: Vec<_> = tracks.iter().zip(1..).map(|(track, at)| name(track, &tracks, at)).collect();
        assert_eq!(
            names,
            [
                "English · Full Subtitles",
                "English · Signs/Songs",
                "German",
                "French · SDH",
                "Track 5",
                "Fansub",
                "Italian"
            ]
        );
    }

    #[test]
    fn whole_words_only() {
        for title in ["S&S", "English [S&S]", "Signs/Songs", "FORCED", "Full Signs é", "ésignsé", "Song"] {
            assert!(says(title, SIGNS), "{title}");
        }
        for title in ["", "S", "Designs", "Signs_Songs", "S&Sx", "ſigns", "Songoku", "歌詞", "Enforced"] {
            assert!(!says(title, SIGNS), "{title}");
        }
        assert!(signs_title("Signs & Songs") && !signs_title("Full Subtitles + Signs") && !signs_title("Dialogue"));
    }

    #[test]
    fn languages_are_named() {
        for (code, name) in [
            ("eng", "English"),
            (" EN ", "English"),
            ("ger", "German"),
            ("chi", "Chinese"),
            ("es-419", "Latin American Spanish"),
            ("zh-Hant", "Traditional Chinese"),
            ("zh-Hant-TW", "Chinese (Traditional, Taiwan)"),
            ("fr-FR", "French (France)"),
            ("en_US", "EN_US"),
            ("mis", "MIS"),
            ("zun", "Zuni"),
        ] {
            assert_eq!(language_name(code).as_deref(), Some(name));
        }
        assert_eq!(language_name("und"), None);
        assert_eq!(language_name("  "), None);
    }
}
