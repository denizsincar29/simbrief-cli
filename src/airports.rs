use crate::{icao, Result};
use serde::Deserialize;
use std::{collections::BTreeMap, fs, path::{Path, PathBuf}, time::Duration};

const SOURCE: &str = "https://davidmegginson.github.io/ourairports-data/airports.csv";
const SEED: &str = include_str!("../data/airports.tsv");

#[derive(Clone, Debug)]
pub struct Airport {
    pub code: String,
    pub iata: String,
    pub name: String,
    pub city: String,
    aliases: Vec<String>,
    search_terms: Vec<String>,
}

fn normalize(s: &str) -> String {
    s.to_lowercase().replace('ё', "е")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
}

fn terms(s: &str) -> Vec<String> {
    let literal = normalize(s);
    let romanized = normalize(&deunicode::deunicode(s));
    if literal == romanized { vec![literal] } else { vec![literal, romanized] }
}

impl Airport {
    fn new(code: String, iata: String, name: String, city: String, aliases: Vec<String>) -> Self {
        let search_terms = std::iter::once(&name).chain(std::iter::once(&city))
            .chain(aliases.iter()).flat_map(|x| terms(x))
            .filter(|x| !x.is_empty()).collect();
        Self { code, iata, name, city, aliases, search_terms }
    }

    pub fn label(&self) -> String {
        if self.iata.is_empty() {
            format!("{} - {}, {}", self.code, self.name, self.city)
        } else {
            format!("{} ({}) - {}, {}", self.code, self.iata, self.name, self.city)
        }
    }

    fn rank(&self, query: &[String]) -> Option<u8> {
        let code = self.code.to_ascii_lowercase();
        let iata = self.iata.to_ascii_lowercase();
        if query.iter().any(|q| q == &code || (!iata.is_empty() && q == &iata)) {
            return Some(0);
        }
        if query.iter().any(|q| self.search_terms.iter().any(|t| t == q)) {
            return Some(1);
        }
        if query.iter().any(|q| code.starts_with(q) || (!iata.is_empty() && iata.starts_with(q))) {
            return Some(2);
        }
        if query.iter().any(|q| self.search_terms.iter().any(|t| t.starts_with(q))) {
            return Some(3);
        }
        if query.iter().any(|q| self.search_terms.iter().any(|t| t.contains(q))) {
            return Some(4);
        }
        None
    }
}

#[derive(Deserialize)]
struct Row {
    #[serde(rename = "type")]
    kind: String,
    ident: String,
    name: String,
    municipality: String,
    #[serde(default)]
    icao_code: String,
    #[serde(default)]
    gps_code: String,
    #[serde(default)]
    iata_code: String,
    #[serde(default)]
    keywords: String,
}

fn parse_csv(bytes: &[u8]) -> Result<BTreeMap<String, Airport>> {
    let mut reader = csv::Reader::from_reader(bytes);
    let mut airports = BTreeMap::new();
    for row in reader.deserialize::<Row>() {
        let row = row?;
        if !matches!(row.kind.as_str(), "large_airport" | "medium_airport" | "small_airport") {
            continue;
        }
        // Older OurAirports dumps lack icao_code. Their identifier or GPS code
        // is not always an official ICAO code; require a four-letter format.
        let code = [&row.icao_code, &row.ident, &row.gps_code].into_iter()
            .find_map(|s| icao(s).ok());
        let Some(code) = code else { continue };
        let aliases = row.keywords.split(',').map(str::trim).filter(|s| !s.is_empty())
            .map(str::to_owned).collect();
        let airport = Airport::new(code.clone(), row.iata_code.to_ascii_uppercase(), row.name, row.municipality, aliases);
        airports.insert(code, airport);
    }
    if airports.is_empty() {
        return Err("airport CSV contained no matching records".into());
    }
    Ok(airports)
}

pub struct AirportDb {
    airports: BTreeMap<String, Airport>,
}

impl AirportDb {
    fn seed() -> Self {
        let mut airports = BTreeMap::new();
        for line in SEED.lines() {
            let fields: Vec<_> = line.split('\t').collect();
            if let [code, iata, name, city, aliases] = fields.as_slice() {
                let airport = Airport::new(code.to_string(), iata.to_string(), name.to_string(),
                    city.to_string(), aliases.split('|').map(str::to_owned).collect());
                airports.insert(airport.code.clone(), airport);
            }
        }
        Self { airports }
    }

    pub fn load() -> Result<Self> {
        let seed = Self::seed();
        let path = db_path()?;
        if !path.exists() {
            return Ok(seed);
        }
        let mut airports = parse_csv(&fs::read(path)?)?;
        // Preserve the starter alias translations without replacing newer airport metadata.
        for (code, local) in seed.airports {
            if let Some(record) = airports.remove(&code) {
                let mut aliases = record.aliases;
                aliases.extend(local.aliases);
                aliases.push(local.name);
                aliases.push(local.city);
                airports.insert(code.clone(), Airport::new(code, record.iata, record.name, record.city, aliases));
            }
        }
        Ok(Self { airports })
    }

    fn ranked(&self, input: &str) -> Vec<(u8, &Airport)> {
        let queries = terms(input);
        if queries[0].is_empty() {
            return Vec::new();
        }
        let mut matches: Vec<_> = self.airports.values()
            .filter_map(|a| a.rank(&queries).map(|rank| (rank, a))).collect();
        matches.sort_by(|(r1, a1), (r2, a2)| r1.cmp(r2).then(a1.code.cmp(&a2.code)));
        matches
    }

    pub fn search(&self, query: &str) -> Vec<&Airport> {
        self.ranked(query).into_iter().map(|(_, a)| a).collect()
    }

    pub fn best(&self, query: &str) -> Vec<&Airport> {
        let ranked = self.ranked(query);
        match ranked.first() {
            Some(&(rank, _)) => ranked.into_iter().take_while(|(r, _)| *r == rank).map(|(_, a)| a).collect(),
            None => Vec::new(),
        }
    }

    pub fn resolve(&self, query: &str) -> std::result::Result<String, String> {
        let normalized = query.trim().to_ascii_uppercase();
        if self.airports.contains_key(&normalized) {
            return Ok(normalized);
        }
        let matches = self.best(query);
        match matches.as_slice() {
            [airport] => Ok(airport.code.clone()),
            [] => icao(query).map_err(|_| format!("Airport not found: {query}. Try airports update or an ICAO code.")),
            _ => {
                let list = matches.iter().take(15).map(|a| a.label()).collect::<Vec<_>>().join("\n");
                Err(format!("Ambiguous airport: {query}. Enter an ICAO code.\n{list}"))
            }
        }
    }
}

fn db_path() -> Result<PathBuf> {
    Ok(dirs::data_local_dir().ok_or("could not locate local data directory")?
        .join("simbrief-cli").join("airports.csv"))
}

pub fn update(from: Option<&Path>) -> Result<usize> {
    let bytes = match from {
        Some(path) => fs::read(path)?,
        None => {
            eprintln!("Downloading OurAirports airport CSV...");
            let client = reqwest::blocking::Client::builder().timeout(Duration::from_secs(90)).build()?;
            client.get(SOURCE).send()?.error_for_status()?.bytes()?.to_vec()
        }
    };
    let count = parse_csv(&bytes)?.len();
    let path = db_path()?;
    if let Some(parent) = path.parent() { fs::create_dir_all(parent)?; }
    // Parse before replacing the previous database.
    fs::write(&path, bytes)?;
    eprintln!("Saved {count} airports to {}", path.display());
    Ok(count)
}

pub fn has_download() -> bool {
    db_path().is_ok_and(|p| p.exists())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolves_codes_and_names() {
        let db = AirportDb::seed();
        for name in ["led", "ulli", "Pulkovo", "пулково", "ПУЛКОВО", "Питер"] {
            assert_eq!(db.resolve(name).unwrap(), "ULLI");
        }
        assert_eq!(db.resolve("архангельск").unwrap(), "ULAA");
        assert_eq!(db.resolve("шереметьево").unwrap(), "UUEE");
        assert!(db.resolve("Москва").unwrap_err().contains("UUEE"));
        assert_eq!(db.resolve("ZZZZ").unwrap(), "ZZZZ");
    }

    #[test]
    fn reads_ourairports_schema_and_skips_closed() {
        let csv = b"type,ident,name,municipality,icao_code,gps_code,iata_code,keywords\nlarge_airport,ULLI,Pulkovo,Saint Petersburg,ULLI,ULLI,LED,\nclosed,XXXX,Closed,Town,XXXX,XXXX,XXX,\n";
        let db = parse_csv(csv).unwrap();
        assert_eq!(db.len(), 1);
        assert_eq!(db["ULLI"].iata, "LED");
    }
}
