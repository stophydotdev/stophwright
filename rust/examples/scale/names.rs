//! What the names on the command line mean.

use stophwright::{Blocked, Until};

use crate::{Error, list};

pub(crate) fn until(name: &str) -> Result<Until, Error> {
    match name {
        "load" => Ok(Until::Load),
        "parsed" => Ok(Until::Parsed),
        _ => Err(format!("unknown until {name}").into()),
    }
}

pub(crate) fn zone(country: &str) -> &'static str {
    match country {
        "DE" => "Europe/Berlin",
        "FR" => "Europe/Paris",
        "JP" => "Asia/Tokyo",
        "GB" => "Europe/London",
        _ => "America/New_York",
    }
}

pub(crate) fn blocks(names: &str) -> Result<Vec<Blocked>, Error> {
    if names == "none" {
        return Ok(Vec::new());
    }
    list(names).iter().map(|name| blocked(name)).collect()
}

fn blocked(name: &str) -> Result<Blocked, Error> {
    Ok(match name {
        "ads" => Blocked::Ads,
        "trackers" => Blocked::Trackers,
        "annoyances" => Blocked::Annoyances,
        "fast" => Blocked::Fast,
        "images" => Blocked::Images,
        "fonts" => Blocked::Fonts,
        "media" => Blocked::Media,
        _ => return Err(format!("unknown block {name}").into()),
    })
}
