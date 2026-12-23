//! What a country's exit implies for a context: its language and its time zone.

/// The language most browsers use in each country, by ISO 3166 code. Others use English.
const LANGUAGES: &str = "\
    AE:ar AL:sq AM:hy AR:es AT:de AZ:az BD:bn BE:nl BG:bg BH:ar BO:es BR:pt BY:ru \
    CH:de CL:es CN:zh CO:es CR:es CY:el CZ:cs DE:de DK:da DO:es DZ:ar EC:es EE:et EG:ar \
    ES:es FI:fi FR:fr GE:ka GR:el GT:es HK:zh HN:es HR:hr HU:hu ID:id IL:he IQ:ar IR:fa \
    IS:is IT:it JO:ar JP:ja KR:ko KW:ar KZ:ru LB:ar LT:lt LU:fr LV:lv MA:fr MD:ro MK:mk \
    MX:es MY:ms NI:es NL:nl NO:nb PA:es PE:es PL:pl PR:es PT:pt PY:es QA:ar RO:ro RS:sr \
    RU:ru SA:ar SE:sv SI:sl SK:sk SV:es TH:th TN:ar TR:tr TW:zh UA:uk UY:es UZ:uz VE:es \
    VN:vi";

/// The time zone of each country's capital: a country with several gets that one.
const ZONES: &str = "\
    AE:Asia/Dubai AL:Europe/Tirane AM:Asia/Yerevan AR:America/Argentina/Buenos_Aires \
    AT:Europe/Vienna AU:Australia/Sydney AZ:Asia/Baku BD:Asia/Dhaka BE:Europe/Brussels \
    BG:Europe/Sofia BH:Asia/Bahrain BO:America/La_Paz BR:America/Sao_Paulo BY:Europe/Minsk \
    CA:America/Toronto CH:Europe/Zurich CL:America/Santiago CN:Asia/Shanghai \
    CO:America/Bogota CR:America/Costa_Rica CY:Asia/Nicosia CZ:Europe/Prague DE:Europe/Berlin \
    DK:Europe/Copenhagen DO:America/Santo_Domingo DZ:Africa/Algiers EC:America/Guayaquil \
    EE:Europe/Tallinn EG:Africa/Cairo ES:Europe/Madrid FI:Europe/Helsinki FR:Europe/Paris \
    GB:Europe/London GE:Asia/Tbilisi GR:Europe/Athens GT:America/Guatemala HK:Asia/Hong_Kong \
    HN:America/Tegucigalpa HR:Europe/Zagreb HU:Europe/Budapest ID:Asia/Jakarta \
    IE:Europe/Dublin IL:Asia/Jerusalem IN:Asia/Kolkata IQ:Asia/Baghdad IR:Asia/Tehran \
    IS:Atlantic/Reykjavik IT:Europe/Rome JO:Asia/Amman JP:Asia/Tokyo KE:Africa/Nairobi \
    KR:Asia/Seoul KW:Asia/Kuwait KZ:Asia/Almaty LB:Asia/Beirut LT:Europe/Vilnius \
    LU:Europe/Luxembourg LV:Europe/Riga MA:Africa/Casablanca MD:Europe/Chisinau \
    MK:Europe/Skopje MX:America/Mexico_City MY:Asia/Kuala_Lumpur NG:Africa/Lagos \
    NI:America/Managua NL:Europe/Amsterdam NO:Europe/Oslo NZ:Pacific/Auckland \
    PA:America/Panama PE:America/Lima PH:Asia/Manila PK:Asia/Karachi PL:Europe/Warsaw \
    PR:America/Puerto_Rico PT:Europe/Lisbon PY:America/Asuncion QA:Asia/Qatar \
    RO:Europe/Bucharest RS:Europe/Belgrade RU:Europe/Moscow SA:Asia/Riyadh \
    SE:Europe/Stockholm SG:Asia/Singapore SI:Europe/Ljubljana SK:Europe/Bratislava \
    SV:America/El_Salvador TH:Asia/Bangkok TN:Africa/Tunis TR:Europe/Istanbul TW:Asia/Taipei \
    UA:Europe/Kyiv US:America/New_York UY:America/Montevideo UZ:Asia/Tashkent \
    VE:America/Caracas VN:Asia/Ho_Chi_Minh ZA:Africa/Johannesburg";

/// The browser locale for a country, such as `de-AT`.
pub(crate) fn locale(country: &str) -> String {
    let language = LANGUAGES
        .split_whitespace()
        .find_map(|pair| pair.strip_prefix(country)?.strip_prefix(':'));
    format!("{}-{country}", language.unwrap_or("en"))
}

pub(crate) fn timezone(country: &str) -> Option<&'static str> {
    ZONES
        .split_whitespace()
        .find_map(|pair| pair.strip_prefix(country)?.strip_prefix(':'))
}
