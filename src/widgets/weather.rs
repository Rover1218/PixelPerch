//! Weather from Open-Meteo (free, no account). Asked only once the user has
//! typed a place; the place's name and position are all that is sent.

use serde_json::Value;

use super::sky::Sky;
use crate::calendar::dates::Day;
use crate::config::TempUnit;
use crate::events::{AppEvent, EventSender};
use crate::i18n::{Lang, current};
use crate::log;
use crate::net::{Net, url_encode};

/// Days shown after today.
pub const DAYS: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub struct DayAhead {
    pub day: Day,
    pub sky: Sky,
    pub high: f32,
    pub low: f32,
}

/// Temperatures are in °C.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// The place's own name, as the service spells it.
    pub place: String,
    /// Its country's two letters.
    pub country: String,
    pub now: f32,
    pub feels: f32,
    pub sky: Sky,
    pub words: &'static str,
    pub is_day: bool,
    /// Today, then the next `DAYS`.
    pub days: Vec<DayAhead>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    NoSuchPlace,
    Offline,
}

/// A WMO weather code's picture and words (in English: `tr` where shown).
pub fn describe(code: i64) -> (Sky, &'static str) {
    match code {
        0 => (Sky::Clear, k!("Clear sky")),
        1 => (Sky::Clear, k!("Mostly clear")),
        2 => (Sky::Partly, k!("Partly cloudy")),
        3 => (Sky::Cloudy, k!("Cloudy")),
        45 | 48 => (Sky::Fog, k!("Fog")),
        51..=57 => (Sky::Rain, k!("Drizzle")),
        61 | 63 | 66 => (Sky::Rain, k!("Rain")),
        65 | 67 => (Sky::Rain, k!("Heavy rain")),
        80..=82 => (Sky::Rain, k!("Showers")),
        71..=77 | 85 | 86 => (Sky::Snow, k!("Snow")),
        95..=99 => (Sky::Storm, k!("Thunderstorm")),
        _ => (Sky::Cloudy, k!("Cloudy")),
    }
}

/// "12°", in the user's unit.
pub fn degrees(celsius: f32, fahrenheit: bool) -> String {
    let t = if fahrenheit { celsius * 9.0 / 5.0 + 32.0 } else { celsius };
    // Never "-0°".
    format!("{}°", t.round() as i32)
}

/// "12°C": for the one that stands alone.
pub fn degrees_unit(celsius: f32, fahrenheit: bool) -> String {
    format!("{}{}", degrees(celsius, fahrenheit), if fahrenheit { 'F' } else { 'C' })
}

/// Where people read temperatures in °F.
const FAHRENHEIT: [&str; 12] = ["US", "PR", "GU", "VI", "AS", "MP", "BS", "KY", "LR", "PW", "FM", "MH"];

/// Whether to show °F: as chosen, or as they do in the place's country.
/// (Windows' region says little: many keep it American elsewhere.)
pub fn fahrenheit(unit: TempUnit, country: &str) -> bool {
    match unit {
        TempUnit::Celsius => false,
        TempUnit::Fahrenheit => true,
        TempUnit::Auto => FAHRENHEIT.contains(&country),
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Place {
    name: String,
    country: String,
    at: (f64, f64),
}

fn parse_place(hit: &Value) -> Option<Place> {
    let text = |key| hit.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    Some(Place { name: hit.get("name")?.as_str()?.to_string(), country: text("country_code"), at: (hit.get("latitude")?.as_f64()?, hit.get("longitude")?.as_f64()?) })
}

/// How many places of one name are asked for.
const MOST_PLACES: usize = 20;

/// A place found, and where it is: its county, region and country, as far
/// as they are known.
#[derive(Clone, Debug, PartialEq)]
struct Hit {
    place: Place,
    county: String,
    region: String,
    country: String,
    /// None for most small places.
    people: Option<u64>,
}

impl Hit {
    /// "Ontario, Canada", with the county too when `long`.
    fn whereabouts(&self, long: bool) -> String {
        let county = if long { self.county.as_str() } else { "" };
        [county, &self.region, &self.country].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
    }

    /// Whether `rest` ("Ontario, Canada", "texas", "US") says it is this one.
    fn is_in(&self, rest: &str) -> bool {
        let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
        let names = [&self.county, &self.region, &self.country, &self.place.country];
        same(rest, &self.whereabouts(false)) || same(rest, &self.whereabouts(true)) || rest.split(',').all(|part| names.iter().any(|n| same(part, n)))
    }
}

/// The places in the service's answer, best match first.
fn parse_hits(v: &Value) -> Vec<Hit> {
    let hits = v.get("results").and_then(Value::as_array).into_iter().flatten();
    hits.filter_map(|h| {
        let text = |key| h.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        let people = h.get("population").and_then(Value::as_u64);
        Some(Hit { place: parse_place(h)?, county: one_name(&text("admin2")), region: one_name(&text("admin1")), country: text("country"), people })
    })
    .collect()
}

/// Chinese regions come with two spellings: "臺灣省 or 台灣省".
fn one_name(s: &str) -> String {
    let first = if s.is_ascii() { s } else { s.split(" or ").next().unwrap_or(s) };
    first.to_string()
}

/// One place to choose from: what to call it so that it can be told from
/// the others, and the place itself. The coordinates are saved with the
/// choice, so it never has to be found again from a label written in a
/// language the interface may no longer be in.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub label: String,
    pub name: String,
    pub country: String,
    pub at: (f64, f64),
}

/// The choices among `hits`, starting with `asked` as typed. One that can't
/// be told from another before it is left out.
fn choices(asked: &str, hits: &[Hit]) -> Vec<Choice> {
    let twice = |h: &Hit| hits.iter().filter(|o| o.whereabouts(false) == h.whereabouts(false)).count() > 1;
    let mut out: Vec<Choice> = Vec::new();
    for h in hits {
        let at = h.whereabouts(twice(h));
        let label = if at.is_empty() { asked.to_string() } else { format!("{asked}, {at}") };
        if !out.iter().any(|c| c.label == label) {
            out.push(Choice { label, name: h.place.name.clone(), country: h.place.country.clone(), at: h.place.at });
        }
    }
    out
}

/// The saved coordinates, when both are there and on Earth.
pub fn saved_at(at: &[f64]) -> Option<(f64, f64)> {
    let &[lat, lon] = at else { return None };
    (lat.is_finite() && lon.is_finite() && (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some((lat, lon))
}

/// The saved place, but only for the `place` value it was saved for:
/// editing `place` by hand must not keep showing the old place.
pub fn saved_choice(
    place: &str,
    saved_for: &str,
    name: &str,
    country: &str,
    at: &[f64],
) -> Option<(String, String, (f64, f64))> {
    let place = place.trim();
    if place.is_empty() || saved_for.trim() != place {
        return None;
    }
    saved_at(at).map(|at| {
        let name = if name.trim().is_empty() { place } else { name.trim() };
        (name.to_string(), country.trim().to_string(), at)
    })
}

/// "2026-12-07"
fn parse_day(s: &str) -> Option<Day> {
    let mut it = s.split('-');
    let day = Day { year: it.next()?.parse().ok()?, month: it.next()?.parse().ok()?, day: it.next()?.parse().ok()? };
    ((1..=12).contains(&day.month) && (1..=31).contains(&day.day)).then_some(day)
}

fn parse_report(place: Place, v: &Value) -> Option<Report> {
    let now = v.get("current")?;
    let num = |v: &Value, key: &str| v.get(key)?.as_f64().map(|n| n as f32);
    let (sky, words) = describe(now.get("weather_code")?.as_i64()?);
    let daily = v.get("daily")?;
    let col = |key: &str| daily.get(key).and_then(Value::as_array);
    let (dates, codes) = (col("time")?, col("weather_code")?);
    let (highs, lows) = (col("temperature_2m_max")?, col("temperature_2m_min")?);
    let days = (0..dates.len())
        .filter_map(|i| {
            Some(DayAhead {
                day: parse_day(dates[i].as_str()?)?,
                sky: describe(codes.get(i)?.as_i64()?).0,
                high: highs.get(i)?.as_f64()? as f32,
                low: lows.get(i)?.as_f64()? as f32,
            })
        })
        .collect();
    let is_day = now.get("is_day").and_then(Value::as_i64) != Some(0);
    Some(Report { place: place.name, country: place.country, now: num(now, "temperature_2m")?, feels: num(now, "apparent_temperature")?, sky, words, is_day, days })
}

/// The language the place index is asked in for `lang`. It has no regional
/// variants, so both Chinese languages are "zh" and Brazilian Portuguese
/// is "pt"; a language it does not know falls back to English there.
fn geocode_language(lang: Lang) -> &'static str {
    match lang {
        Lang::PtBr => "pt",
        Lang::ZhCn | Lang::ZhTw => "zh",
        _ => lang.code(),
    }
}

/// The language a name written in a non-Latin script is most likely in, so
/// it can be looked up even when the interface is in another language.
/// Kanji alone read as Chinese: with a Japanese interface that language is
/// asked first anyway (see `search_languages`).
fn script_language(name: &str) -> Option<&'static str> {
    // Kana anywhere means Japanese, even after kanji: 富士見ヶ丘.
    if name.chars().any(|c| ('\u{3040}'..='\u{30ff}').contains(&c)) {
        return Some("ja");
    }
    name.chars().find_map(|c| match c {
        '\u{3040}'..='\u{30ff}' => Some("ja"),
        '\u{ac00}'..='\u{d7a3}' => Some("ko"),
        '\u{4e00}'..='\u{9fff}' => Some("zh"),
        '\u{0400}'..='\u{04ff}' => Some("ru"),
        '\u{0590}'..='\u{05ff}' => Some("he"),
        '\u{0900}'..='\u{097f}' => Some("hi"),
        _ => None,
    })
}

/// The languages to ask the place index in for `name`, best first. The
/// index matches a name only in the language asked for, so a Chinese name
/// asked for in English finds nothing: the interface language goes first,
/// then the name's own script, then English. With an English interface a
/// non-Latin name goes in its own script first, as English cannot match it.
fn search_languages(name: &str, lang: Lang) -> Vec<&'static str> {
    let ui = geocode_language(lang);
    let script = script_language(name);
    let order = match script {
        Some(s) if ui == "en" => [Some(s), Some(ui), Some("en")],
        _ => [Some(ui), script, Some("en")],
    };
    let mut out: Vec<&'static str> = Vec::new();
    for language in order.into_iter().flatten() {
        if !out.contains(&language) {
            out.push(language);
        }
    }
    out
}

/// The places the index has under `name`; `None` without an answer.
fn search_in(net: &Net, name: &str, most: usize, language: &str) -> windows::core::Result<Option<Vec<Hit>>> {
    let find = format!("https://geocoding-api.open-meteo.com/v1/search?name={}&count={most}&language={language}&format=json", url_encode(name));
    Ok(net.json(&find)?.map(|v| parse_hits(&v)))
}

/// The same, in each spelling a Chinese name may have there.
fn search_by(net: &Net, name: &str, most: usize, language: &str) -> windows::core::Result<Option<Vec<Hit>>> {
    if language == "zh" && script_language(name) == Some("zh") { search_chinese(net, name, most) } else { search_in(net, name, most, language) }
}

/// Asked in each of `search_languages` until one of them finds something.
fn search(net: &Net, name: &str, most: usize) -> windows::core::Result<Option<Vec<Hit>>> {
    for language in search_languages(name, current()) {
        let Some(hits) = search_by(net, name, most, language)? else { return Ok(None) };
        if !hits.is_empty() {
            return Ok(Some(hits));
        }
    }
    Ok(Some(Vec::new()))
}

/// The spellings a Chinese `name` is asked for in, and those for when none of
/// them is known. The index has each city under one only: 台北市 and 高雄市, but
/// 臺中市, and 澳门 for 澳門. Without the 市, 高雄 is only a place in Sichuan (#498).
fn chinese_spellings(name: &str) -> [Vec<String>; 2] {
    let with_city = |names: &[String]| {
        let mut out: Vec<String> = Vec::new();
        for n in names {
            for n in [(!n.ends_with('市')).then(|| format!("{n}市")), Some(n.clone())].into_iter().flatten() {
                if !out.contains(&n) {
                    out.push(n);
                }
            }
        }
        out
    };
    let typed = with_city(&[name.to_string(), name.replace('台', "臺")]);
    let simple = with_city(&[simplified(name)]).into_iter().filter(|n| !typed.contains(n)).collect();
    [typed, simple]
}

/// `s` in simplified characters, as Windows writes them.
fn simplified(s: &str) -> String {
    use windows::Win32::Globalization::{LCMAP_SIMPLIFIED_CHINESE, LCMapStringEx};
    let from: Vec<u16> = s.encode_utf16().collect();
    let mut to = vec![0u16; from.len() * 2 + 1];
    let n = unsafe { LCMapStringEx(windows::core::w!("zh-CN"), LCMAP_SIMPLIFIED_CHINESE, &from, Some(&mut to), None, None, windows::Win32::Foundation::LPARAM(0)) };
    if n > 0 { String::from_utf16_lossy(&to[..n as usize]) } else { s.to_string() }
}

/// The places with a Chinese `name`, in whatever spelling, large cities first.
fn search_chinese(net: &Net, name: &str, most: usize) -> windows::core::Result<Option<Vec<Hit>>> {
    for spellings in chinese_spellings(name) {
        let mut lists = Vec::new();
        for n in spellings {
            let Some(hits) = search_in(net, &n, MOST_PLACES, "zh")? else { return Ok(None) };
            lists.push(hits);
        }
        let hits = largest_first(lists, most);
        if !hits.is_empty() {
            return Ok(Some(hits));
        }
    }
    Ok(Some(Vec::new()))
}

/// The `most` largest places of `lists`, each once; the rest keep their order.
fn largest_first(lists: Vec<Vec<Hit>>, most: usize) -> Vec<Hit> {
    let mut out: Vec<Hit> = Vec::new();
    for h in lists.into_iter().flatten() {
        if !out.iter().any(|o| o.place.at == h.place.at) {
            out.push(h);
        }
    }
    out.sort_by_key(|h| std::cmp::Reverse(h.people.unwrap_or(0)));
    out.truncate(most);
    out
}

/// The first hit, across one list of hits per language asked, that `rest`
/// ("Ontario, Canada") says is the place meant. A label saved in English
/// only matches the English list, so earlier lists must not stop the search.
fn first_matching<'a>(lists: &'a [Vec<Hit>], rest: &str) -> Option<&'a Hit> {
    lists.iter().flatten().find(|h| h.is_in(rest))
}

/// The one place `asked` means: "London", or "London, Ontario, Canada" as
/// chosen from `find`'s list.
fn locate(net: &Net, asked: &str) -> windows::core::Result<Result<Place, Trouble>> {
    if let Some((name, rest)) = asked.split_once(',').filter(|(n, r)| !n.trim().is_empty() && !r.trim().is_empty()) {
        let name = name.trim();
        let mut lists = Vec::new();
        for language in search_languages(name, current()) {
            let Some(hits) = search_by(net, name, MOST_PLACES, language)? else { return Ok(Err(Trouble::Offline)) };
            lists.push(hits);
            if let Some(h) = first_matching(&lists, rest) {
                return Ok(Ok(Place { name: h.place.name.clone(), country: h.place.country.clone(), at: h.place.at }));
            }
        }
    }
    let Some(hits) = search(net, asked, 1)? else { return Ok(Err(Trouble::Offline)) };
    Ok(hits.into_iter().next().map(|h| h.place).ok_or(Trouble::NoSuchPlace))
}

fn look_up(asked: &str) -> windows::core::Result<Result<Report, Trouble>> {
    let net = Net::new()?;
    let place = match locate(&net, asked)? {
        Ok(p) => p,
        Err(t) => return Ok(Err(t)),
    };
    forecast(&net, place)
}

/// The weather at a place already chosen: no name is looked up, so the
/// interface language cannot lose it.
fn forecast(net: &Net, place: Place) -> windows::core::Result<Result<Report, Trouble>> {
    let (lat, lon) = place.at;
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.2}&longitude={lon:.2}\
         &current=temperature_2m,apparent_temperature,weather_code,is_day\
         &daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days={}",
        DAYS + 1
    );
    Ok(net.json(&url)?.and_then(|v| parse_report(place, &v)).ok_or(Trouble::Offline))
}

/// Looks for the places called `asked` in the background; `AppEvent::Places`
/// brings each choice (none when it couldn't be asked).
pub fn find(asked: String, tx: EventSender) {
    crate::net::spawn("places", move || {
        let found = Net::new().and_then(|net| search(&net, &asked, MOST_PLACES)).unwrap_or_else(|e| {
            log::debug(&format!("looking for a place failed: {:#010x}", e.code().0));
            None
        });
        let choices = choices(&asked, &found.unwrap_or_default());
        tx.send(AppEvent::Places { asked, choices });
    });
}

/// Asks in the background; `AppEvent::Weather` brings the answer. With
/// `chosen` (name, country and coordinates saved when the place was
/// picked) the forecast is asked for directly; without it, `place` is
/// looked up by name.
pub fn fetch(place: String, chosen: Option<(String, String, (f64, f64))>, tx: EventSender) {
    crate::net::spawn("weather", move || {
        let at = chosen.as_ref().map(|c| c.2);
        let answer = match chosen {
            Some((name, country, at)) => Net::new().and_then(|net| forecast(&net, Place { name, country, at })),
            None => look_up(&place),
        }
        .unwrap_or_else(|e| {
            log::debug(&format!("weather failed: {:#010x}", e.code().0));
            Err(Trouble::Offline)
        });
        tx.send(AppEvent::Weather { place, at, answer });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = r#"{"current":{"time":"2026-12-06T21:00","temperature_2m":9.0,"apparent_temperature":7.1,"weather_code":3,"is_day":0},
        "daily":{"time":["2026-12-06","2026-12-07"],"weather_code":[3,61],"temperature_2m_max":[9.4,8.9],"temperature_2m_min":[8.7,-7.4]}}"#;

    fn london() -> Place {
        Place { name: "London".into(), country: "GB".into(), at: (51.5, -0.12) }
    }

    #[test]
    fn the_unit_is_the_places_own_unless_chosen() {
        assert!(!fahrenheit(TempUnit::Auto, "IN") && fahrenheit(TempUnit::Auto, "US") && !fahrenheit(TempUnit::Auto, ""));
        assert!(fahrenheit(TempUnit::Fahrenheit, "IN") && !fahrenheit(TempUnit::Celsius, "US"));
        assert_eq!((degrees_unit(19.4, false), degrees_unit(19.4, true)), ("19°C".into(), "67°F".into()));
    }

    #[test]
    fn reads_the_services_answer() {
        let r = parse_report(london(), &serde_json::from_str(ANSWER).unwrap()).unwrap();
        assert_eq!((r.place.as_str(), r.country.as_str()), ("London", "GB"));
        assert_eq!((r.now, r.feels, r.words, r.is_day), (9.0, 7.1, "Cloudy", false));
        assert_eq!(r.days[1], DayAhead { day: Day { year: 2026, month: 12, day: 7 }, sky: Sky::Rain, high: 8.9, low: -7.4 });
    }

    #[test]
    fn an_answer_without_a_place_or_weather_is_no_answer() {
        assert_eq!(parse_hits(&serde_json::json!({ "generationtime_ms": 0.1 })), vec![]);
        assert_eq!(parse_report(london(), &serde_json::json!({ "error": true })), None);
        let hit = serde_json::json!({ "results": [{ "name": "London", "country_code": "GB", "latitude": 51.5, "longitude": -0.12 }] });
        assert_eq!(parse_hits(&hit).into_iter().map(|h| h.place).collect::<Vec<_>>(), vec![london()]);
    }

    fn hit(county: &str, region: &str, country: &str, code: &str) -> Hit {
        Hit { place: Place { country: code.into(), ..london() }, county: county.into(), region: region.into(), country: country.into(), people: None }
    }

    #[test]
    fn places_of_one_name_are_told_apart_and_found_again_by_what_they_were_called() {
        let hits = [
            hit("Greater London", "England", "United Kingdom", "GB"),
            hit("", "Ontario", "Canada", "CA"),
            hit("Laurel", "Kentucky", "United States", "US"),
            hit("Pope", "Kentucky", "United States", "US"),
            hit("Pope", "Kentucky", "United States", "US"),
        ];
        let names: Vec<String> = choices("London", &hits).into_iter().map(|c| c.label).collect();
        assert_eq!(
            names,
            ["London, England, United Kingdom", "London, Ontario, Canada", "London, Laurel, Kentucky, United States", "London, Pope, Kentucky, United States"]
        );
        for (i, name) in names.iter().enumerate() {
            let rest = name.split_once(',').unwrap().1;
            assert_eq!(hits.iter().position(|h| h.is_in(rest)), Some(i), "{name}");
        }
        // By hand, in fewer words.
        assert!(hits[1].is_in("ontario") && hits[1].is_in(" CA") && !hits[0].is_in("Ontario"));
        // Known by its name only.
        assert_eq!(choices("Atlantis", &[hit("", "", "", "")])[0].label, "Atlantis");
    }

    #[test]
    fn a_place_is_looked_up_in_a_language_that_can_match_its_name() {
        assert_eq!(geocode_language(Lang::ZhTw), "zh");
        assert_eq!(geocode_language(Lang::ZhCn), "zh");
        assert_eq!(geocode_language(Lang::PtBr), "pt");
        assert_eq!(geocode_language(Lang::Ja), "ja");
        // The interface language first, then the name's script, then English.
        assert_eq!(search_languages("Shenzhen", Lang::ZhTw), ["zh", "en"]);
        assert_eq!(search_languages("London", Lang::En), ["en"]);
        assert_eq!(search_languages("東京", Lang::Ja), ["ja", "zh", "en"]);
        assert_eq!(search_languages("富士見ヶ丘", Lang::En), ["ja", "en"]);
        // An English interface cannot match a non-Latin name, so its own
        // script goes first.
        assert_eq!(search_languages("深圳", Lang::En), ["zh", "en"]);
        assert_eq!(search_languages("Москва", Lang::En), ["ru", "en"]);
        assert_eq!(search_languages("서울", Lang::En), ["ko", "en"]);
    }

    #[test]
    fn degrees_round_in_either_unit() {
        assert_eq!(degrees(9.4, false), "9°");
        assert_eq!(degrees(-0.4, false), "0°");
        assert_eq!(degrees(0.0, true), "32°");
        assert_eq!(degrees(37.0, true), "99°");
    }

    #[test]
    fn unknown_codes_still_have_a_picture() {
        assert_eq!(describe(95).0, Sky::Storm);
        assert_eq!(describe(1234).0, Sky::Cloudy);
    }

    #[test]
    fn a_chinese_city_is_asked_for_in_every_spelling_the_index_may_have() {
        let of = |n: &str| chinese_spellings(n);
        assert_eq!(of("高雄")[0], ["高雄市", "高雄"]);
        assert_eq!(of("台中")[0], ["台中市", "台中", "臺中市", "臺中"]);
        assert_eq!(of("台北市")[0], ["台北市", "臺北市"]);
        assert_eq!(of("澳門"), [vec!["澳門市".to_string(), "澳門".into()], vec!["澳门市".into(), "澳门".into()]]);
        assert!(of("深圳")[1].is_empty(), "nothing else to try");
        assert_eq!(of("臺北")[1], ["台北市", "台北"]);
    }

    #[test]
    fn a_large_city_comes_before_a_village_of_the_same_name() {
        let hit = |name: &str, lat: f64, people| Hit { place: Place { name: name.into(), country: "".into(), at: (lat, 0.0) }, county: String::new(), region: String::new(), country: String::new(), people };
        let lists = || vec![vec![hit("village", 1.0, None), hit("other", 2.0, None)], vec![hit("city", 3.0, Some(2_700_000)), hit("village", 1.0, None)]];
        let names = |most| largest_first(lists(), most).into_iter().map(|h| h.place.name).collect::<Vec<_>>();
        assert_eq!(names(9), ["city", "village", "other"]);
        assert_eq!(names(1), ["city"]);
        assert_eq!((one_name("臺灣省 or 台灣省"), one_name("Here or There")), ("臺灣省".into(), "Here or There".into()));
    }

    #[test]
    fn a_saved_english_label_matches_in_the_english_list() {
        let hit = |region: &str, country: &str| Hit {
            place: Place { name: "Paris".into(), country: "FR".into(), at: (48.85, 2.35) },
            county: String::new(),
            region: region.into(),
            country: country.into(),
            people: None,
        };
        // German first: hits, but none the saved English suffix matches.
        let lists = [vec![hit("Île-de-France", "Frankreich")], vec![hit("Île-de-France Region", "France")]];
        assert_eq!(first_matching(&lists, " Île-de-France Region, France").map(|h| h.country.as_str()), Some("France"));
        assert!(first_matching(&lists[..1], " Île-de-France Region, France").is_none());
    }

    #[test]
    fn a_choice_carries_the_place_itself_not_only_its_label() {
        let hits = [hit("", "Ontario", "Canada", "CA")];
        let choice = &choices("London", &hits)[0];
        assert_eq!((choice.label.as_str(), choice.name.as_str(), choice.country.as_str(), choice.at), ("London, Ontario, Canada", "London", "CA", (51.5, -0.12)));
        assert_eq!(saved_at(&[51.5, -0.12]), Some((51.5, -0.12)));
        assert_eq!(saved_at(&[]), None);
        assert_eq!(saved_at(&[91.0, 0.0]), None);
        assert_eq!(saved_at(&[f64::NAN, 0.0]), None);
    }

    #[test]
    fn saved_coordinates_belong_to_one_place_value() {
        let at = [51.5, -0.12];
        // Same `place` value: reused, whatever the interface language.
        assert_eq!(
            saved_choice("London, Ontario, Canada", "London, Ontario, Canada", "London", "CA", &at),
            Some(("London".into(), "CA".into(), (51.5, -0.12)))
        );
        // `place` edited by hand: the old coordinates must not win.
        assert_eq!(saved_choice("Paris", "London, Ontario, Canada", "London", "CA", &at), None);
        // No binding recorded (saved before this key existed): look up.
        assert_eq!(saved_choice("London", "", "London", "CA", &at), None);
        assert_eq!(saved_choice("", "", "London", "CA", &at), None);
    }

    /// Network check, run by hand: `cargo test weather_for_a_big_city -- --ignored`.
    #[test]
    #[ignore]
    fn weather_for_a_big_city() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let r = look_up("London").unwrap().unwrap();
        assert_eq!((r.place.as_str(), r.country.as_str(), r.days.len()), ("London", "GB", DAYS + 1));
        assert_eq!(look_up("Qqzzxxyyvv").unwrap(), Err(Trouble::NoSuchPlace));
        // A Chinese name, asked for in Chinese even with an English interface.
        let shenzhen = look_up("深圳").unwrap().unwrap();
        assert_eq!(shenzhen.country.as_str(), "CN");
        // Taiwan's cities, each known under one spelling only (#498).
        for (asked, country) in [("台北", "TW"), ("臺北", "TW"), ("高雄", "TW"), ("台中", "TW"), ("台南", "TW"), ("新北", "TW"), ("澳門", "MO"), ("香港", "HK"), ("上海", "CN"), ("東京", "JP"), ("高雄, 台湾", "TW")] {
            assert_eq!(look_up(asked).unwrap().unwrap().country, country, "{asked}");
        }
        let canada = look_up("London, Ontario, Canada").unwrap().unwrap();
        assert_eq!((canada.place.as_str(), canada.country.as_str()), ("London", "CA"));
        // A name that many Chinese towns have.
        let net = Net::new().unwrap();
        let hits = search(&net, "Chaoyang", MOST_PLACES).unwrap().unwrap();
        let names: Vec<String> = choices("Chaoyang", &hits).into_iter().map(|c| c.label).collect();
        assert!(names.len() > 1, "{} places", names.len());
        for name in names.iter().take(4) {
            assert!(look_up(name).unwrap().is_ok());
        }
    }
}
