"""i18n_ocr — Bilingual (English + Spanish es-ES) OCR token dictionary for Evony.

Centralizes UI button labels, screen markers, popup signals, and boss names so the
bot works identically whether Evony is running in English or Spanish.
"""

from __future__ import annotations

import unicodedata

TOKENS: dict[str, tuple[str, ...]] = {
    # Navigation / City
    "alliance": ("alliance", "alianza"),
    "mail": ("mail", "correo", "mensajes"),
    "cancel": ("cancel", "cancelar"),
    "confirm": ("confirm", "confirmar"),
    "restart": ("restart", "reiniciar"),
    "quit": ("quit", "salir"),
    "disconnect": (
        "disconnected", "someone login", "desconectado",
        "iniciado sesion", "otro dispositivo", "volver a conectar",
    ),
    "exit_game": ("exit the game", "salir del juego"),

    # Alliance War / Rallies
    "alliance_war": ("alliance war", "guerra de alianza", "guerra de la alianza"),
    "monster_war": ("monster war", "guerra de monstruos", "guerra monstruos", "jefe"),
    "war_sub": ("monster war", "rallying", "pvp war", "guerra de monstruos", "reuniendo", "guerra jcj"),
    "join": ("join", "unirse", "unir"),
    "joined": ("joined", "unido", "unidos"),
    "march": ("march", "marchar"),
    "preset": ("preset", "preajuste", "preestablecido"),
    "auto_join": ("auto-join", "auto join", "autounirse", "unirse auto", "union automatica"),
    "monthly_card": (
        "rally monthly card", "monthly card", "rally card",
        "tarjeta mensual de rally", "tarjeta mensual", "tarjeta de rally",
        "privilege card", "tarjeta de privilegio", "auto-join card",
        "unlock auto-join", "desbloquear autounirse", "membership", "membresia",
    ),

    # Boss Hunting / Rally Creation
    "attack": ("attack", "atacar"),
    "rally": ("alliance war", "rally", "reunion", "guerra de alianza", "atacar en grupo"),
    "search": ("search", "buscar"),
    "boss": ("boss", "jefe", "monstruo"),
    "world_map": ("world map", "mapa del mundo", "mapa mundial"),

    # Stamina & Items
    "monarch": ("monarch", "monarca"),
    "use_item": ("use item", "select an item", "usar objeto", "selecciona un objeto", "seleccionar objeto"),
    "use": ("use", "usar"),

    # Shield / Gather / Dailies
    "city_buff": ("city buff", "mejora de ciudad", "beneficio de ciudad"),
    "truce_agreement": ("truce agreement", "acuerdo de tregua", "tregua"),
    "gather": ("gather", "recolectar"),
    "food": ("farm", "food", "granja", "comida"),
    "lumber": ("sawmill", "lumber", "aserradero", "madera"),
    "stone": ("quarry", "stone", "cantera", "piedra"),
    "ore": ("mine", "ore", "mina", "mineral"),
    "alliance_help": ("help", "help all", "ayuda", "ayudar a todos"),
    "alliance_gift": ("alliance gift", "regalo de alianza", "cofre de alianza"),
    "claim": ("claim", "claim all", "reclamar", "recoger todo", "recoger"),

    # Popups / Sales / Currency
    "sale_words": (
        "chf", "eur", "usd", "€", "$", "purchase", "comprar", "%return",
        "unlock privileges", "desbloquear privilegios", "flash sale", "oferta relampago",
        "tech leap", "super value", "super valor", "running of the bulls", "bounty cave",
        "daily gems for", "right of mining", "paquete", "oferta limitada",
    ),
    "banner_words": (
        "congratulations", "felicidades", "enhorabuena", "obtained", "obtenido",
        "you have received", "has recibido", "reward received", "recompensa recibida",
        "subordinate city", "ciudad subordinada", "all accept", "aceptar todo",
        "revival time", "instant heal", "curacion instantanea",
        "post-war revival", "daily rewards", "recompensas diarias",
        "sign-in reward", "advanced daily",
    ),
    "pack_words": (
        "package coupon", "coupon will expire", "cupon", "double down",
        "remaining claims", "privilege rewards", "recompensas de privilegio",
    ),
    "store_words": ("membership", "membresia", "on sale", "en oferta"),
}

# Canonical boss name -> accepted EN/ES aliases (lowercase, accent-stripped)
BOSS_ALIASES: dict[str, tuple[str, ...]] = {
    "ymir": ("ymir",),
    "cerberus": ("cerberus", "cerbero"),
    "hydra": ("hydra", "hidra"),
    "bayard": ("bayard", "bayardo"),
    "pan": ("pan",),
    "viking": ("viking", "vikingo"),
    "golem": ("golem",),
    "griffin": ("griffin", "grifo"),
    "ifrit": ("ifrit",),
    "kamaitachi": ("kamaitachi",),
    "pharaoh": ("pharaoh", "faraon"),
    "baphomet": ("baphomet", "bafomet"),
    "typhon": ("typhon", "tifon"),
    "sphinx": ("sphinx", "esfinge"),
    "witch": ("witch", "bruja"),
    "pumpkin": ("pumpkin", "calabaza"),
    "warlord": ("warlord", "senor de la guerra"),
    "turtle": ("turtle", "tortuga"),
    "knight": ("knight", "caballero"),
    "dragon": ("dragon",),
}


def normalize(text: str) -> str:
    """Lowercase and strip Spanish accents/diacritics for reliable OCR matching."""
    nfkd = unicodedata.normalize("NFKD", str(text))
    return "".join(c for c in nfkd if not unicodedata.combining(c)).lower().strip()


def join_tokens(ocr_tokens) -> str:
    """Join RapidOCR [(text, (cx, cy), conf), ...] into one normalized string."""
    return " ".join(normalize(t) for t, *_ in (ocr_tokens or []))


def has_any(text: str, key: str) -> bool:
    """True if normalized `text` contains any EN or ES variant for `key`.
    Matches both spaced and spaceless forms (RapidOCR at 540x960 often omits spaces,
    e.g. 'AllianceWar', 'TruceAgreement', 'MonsterWar')."""
    norm = normalize(text)
    flat = norm.replace(" ", "")
    for tok in TOKENS.get(key, ()):
        if tok in norm or tok.replace(" ", "") in flat:
            return True
    return False


def is_exact_any(text: str, key: str) -> bool:
    """True if normalized `text` equals any EN or ES variant for `key`."""
    norm = normalize(text)
    flat = norm.replace(" ", "")
    for tok in TOKENS.get(key, ()):
        if norm == tok or flat == tok.replace(" ", ""):
            return True
    return False


def find_token(ocr_tokens, key: str, min_conf: float = 0.5,
               xmin: int = 0, ymin: int = 0, exact: bool = False):
    """Find the first OCR token matching any EN/ES variant of `key` (space-tolerant).
    Returns (cx, cy) or None."""
    variants = TOKENS.get(key, ())
    for txt, (cx, cy), conf in (ocr_tokens or []):
        if conf < min_conf or cx < xmin or cy < ymin:
            continue
        norm = normalize(txt)
        flat = norm.replace(" ", "")
        if exact:
            matched = any(norm == v or flat == v.replace(" ", "") for v in variants)
        else:
            matched = any(v in norm or v.replace(" ", "") in flat for v in variants)
        if matched:
            return (cx, cy)
    return None


def is_monthly_card(text: str) -> bool:
    """True when the Rally Monthly Card / Auto-Join upsell popup is visible."""
    return has_any(text, "monthly_card") or (has_any(text, "auto_join") and has_any(text, "sale_words"))


def canonical_boss(name: str) -> str | None:
    """Map an EN/ES boss label (e.g. 'Cerbero', 'Ymir') to its canonical key."""
    norm = normalize(name)
    for canon, aliases in BOSS_ALIASES.items():
        if any(a in norm for a in aliases):
            return canon
    return None


def _selftest() -> bool:
    ok = True
    ok &= normalize("Guerra de Alianza / Faraón / Unión") == "guerra de alianza / faraon / union"
    ok &= has_any("Guerra de Alianza", "alliance_war") and has_any("Alliance War", "alliance_war")
    ok &= is_exact_any("Unirse", "join") and is_exact_any("Join", "join")
    ok &= not is_exact_any("Unido", "join") and has_any("Unido", "joined")
    ok &= has_any("€ 4.99 Oferta", "sale_words") and has_any("CHF 8.76", "sale_words")
    ok &= canonical_boss("Nv.14 Cerbero") == "cerberus"
    ok &= canonical_boss("Lv.4 Ymir") == "ymir"
    ok &= canonical_boss("Esfinge Nv.3") == "sphinx"

    toks = [("Correo", (490, 840), 0.92), ("Unirse", (420, 300), 0.88)]
    ok &= find_token(toks, "join", xmin=380, exact=True) == (420, 300)
    ok &= find_token(toks, "mail", xmin=380) == (490, 840)

    print("SELF-TEST:", "PASS" if ok else "FAIL")
    return ok


if __name__ == "__main__":
    raise SystemExit(0 if _selftest() else 1)
