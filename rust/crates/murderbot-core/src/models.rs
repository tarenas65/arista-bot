//! Persistent data models: Role Profiles, 14 Pandora Games tasks + Boss Hunter, Global Settings.
//!
//! RECONSTRUCCIÓN (2026-12-21, ~23:30 CET) — LEER ANTES DE COMPILAR.
//! La versión anterior de este archivo (la de Tomás, con el catálogo de jefes,
//! los roles de instancia y las reglas por jefe) se perdió al sobrescribirla
//! con la versión vieja de GitHub. Este archivo parte de la versión vieja que
//! quedó en el PC (que ya incluye la tarea `regalos`) y AÑADE todas las
//! definiciones que los archivos intactos (`collectives.rs`, `rally_manual.rs`,
//! `vikings.rs`, `supervisor.rs`) usan y que faltaban. Cada definición se
//! infirió de sus usos literales en esos archivos (sobre todo de los tests
//! `#[cfg(test)]`, que construyen los tipos campo a campo). Lo que se pudo
//! inferir con seguridad está implementado tal cual; lo que NO se pudo
//! recuperar con exactitud (el catálogo completo de 45 jefes, los 23 jefes
//! de mapa B1..B23, los valores por defecto de algunos campos) está marcado
//! con `// RECONSTRUIDO (mejor estimación)` y puede diferir del original.
//! ESTE ARCHIVO SOLO NO BASTA PARA COMPILAR: `engine.rs` e `i18n.rs` también
//! fueron sobrescritos y les faltan cosas (ver INFORME.md). Hay que compilar
//! con `cargo build` en el PC y pegar los primeros errores.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoleProfile {
    Main,
    RallySetter,
    Farm,
    Gatherer,
    Trainer,
    Custom,
}

impl Default for RoleProfile {
    fn default() -> Self {
        Self::Farm
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlobalConfig {
    pub intervalo_segundos: u64,
    pub svs: bool,
    pub idioma_juego: String, // "auto" | "es" | "en"
    pub dry_run: bool,
    /// Catálogo editable de jefes (lo usa `vikings.rs` vía `st.config.catalogo_jefes`).
    #[serde(default = "default_boss_catalog")]
    pub catalogo_jefes: Vec<BossCatalogEntry>,
    /// Catálogo editable de entidades del buscador (Papá Noel, estatuas...).
    /// RECONSTRUIDO (pass 3): lo usa `murderbot-web` (main.rs:520 y ss.).
    #[serde(default = "default_entity_catalog")]
    pub catalogo_entidades: Vec<MapEntityCatalogEntry>,
}

impl Default for GlobalConfig {
    fn default() -> Self {
        Self {
            intervalo_segundos: 30,
            svs: true,
            idioma_juego: "auto".into(),
            dry_run: true,
            catalogo_jefes: default_boss_catalog(),
            catalogo_entidades: default_entity_catalog(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RallyTask {
    pub activa: bool,
    pub preset: u8,
    pub por_vuelta: u8,
    pub reserva_marchas: u8,
    pub tropa_t1: String, // "Caballo 1" | "Arquero 1" | "Terrestre 1"
    pub rallies: Vec<String>,
    pub solo_jefes: bool,
    pub max_segundos: u32,
    /// Jefes permitidos para unirse (vacío = todos). Lo usa `rally_manual.rs`.
    #[serde(default)]
    pub jefes_permitidos: Vec<String>,
    /// "preset" | "manual". Lo usa `rally_manual.rs` (por defecto "preset",
    /// también para cuentas guardadas antiguas sin este campo).
    #[serde(default = "default_modo_seleccion")]
    pub modo_seleccion: String,
    /// General principal por defecto al unirse (Nathan Green).
    #[serde(default = "default_general_principal")]
    pub general_principal_union: String,
    /// General asistente por defecto al unirse (Baibars).
    #[serde(default = "default_general_asistente")]
    pub general_asistente_union: String,
    /// Qué hacer si falta el general principal: "sin_general" (envía la
    /// tropa sin general, nunca bloquea) o "favorito" (usa un favorito libre).
    #[serde(default = "default_fallback_sin_general")]
    pub fallback_sin_general: String,
    /// Generales que valen como "estamina" (p. ej. Nathaniel Greene).
    #[serde(default)]
    pub generales_estamina: Vec<String>,
    /// Configuración militar independiente para cada cuenta/marcha.
    #[serde(default = "default_configuracion_militar")]
    pub configuracion_militar: String,
    /// Configuración de servicio independiente para tareas de estamina,
    /// recolección, ayuda o entrenamiento.
    #[serde(default = "default_configuracion_servicio")]
    pub configuracion_servicio: String,
    /// Si es true, el asistente también puede salir de favoritos.
    #[serde(default)]
    pub usar_asistente_favorito: bool,
    /// Si es true, los generales (principal y asistente) pueden salir de
    /// favoritos al unirse a un rally. Lo usa `rally_manual.rs:1312`.
    /// RECONSTRUIDO: campo que faltaba en la primera reconstrucción.
    #[serde(default)]
    pub usar_generales_favoritos: bool,
    /// true = el Auto-Join nativo del juego (Rally Monthly Card) está en uso.
    #[serde(default)]
    pub use_builtin_autojoin: bool,
    /// Marca de tiempo (ms) en la que se desactivó el Auto-Join por caducidad.
    #[serde(default)]
    pub autojoin_disabled_at: Option<i64>,
}

fn default_modo_seleccion() -> String {
    "preset".into()
}
fn default_general_principal() -> String {
    "Nathan Green".into()
}
fn default_general_asistente() -> String {
    "Baibars".into()
}
fn default_fallback_sin_general() -> String {
    "sin_general".into()
}
fn default_configuracion_militar() -> String {
    "caballeria".into()
}
fn default_configuracion_servicio() -> String {
    "estamina".into()
}

impl Default for RallyTask {
    fn default() -> Self {
        Self {
            activa: true,
            preset: 1,
            por_vuelta: 10,
            reserva_marchas: 0,
            tropa_t1: "Caballo 1".into(),
            rallies: vec!["Boss Monster".into(), "Warlord".into()],
            solo_jefes: true,
            max_segundos: 300,
            jefes_permitidos: Vec::new(),
            modo_seleccion: default_modo_seleccion(),
            general_principal_union: default_general_principal(),
            general_asistente_union: default_general_asistente(),
            fallback_sin_general: default_fallback_sin_general(),
            generales_estamina: Vec::new(),
            configuracion_militar: default_configuracion_militar(),
            configuracion_servicio: default_configuracion_servicio(),
            usar_asistente_favorito: false,
            usar_generales_favoritos: false,
            use_builtin_autojoin: false,
            autojoin_disabled_at: None,
        }
    }
}

impl RallyTask {
    /// true cuando el bot debe unirse de forma manual (Auto-Join nativo apagado).
    pub fn manual_enabled(&self) -> bool {
        !self.use_builtin_autojoin && self.activa
    }

    /// Si el Auto-Join nativo estaba en uso, lo apaga y guarda cuándo.
    /// Devuelve true solo la primera vez (la segunda ya no cambia nada).
    pub fn disable_expired_autojoin(&mut self, now_ms: i64) -> bool {
        if !self.use_builtin_autojoin {
            return false;
        }
        self.use_builtin_autojoin = false;
        self.autojoin_disabled_at = Some(now_ms);
        true
    }

    /// true cuando la falta de general se resuelve con un favorito libre.
    pub fn join_fallback_is_favorite(&self) -> bool {
        self.fallback_sin_general.trim().eq_ignore_ascii_case("favorito")
    }

    /// RECONSTRUIDO (pass 3): recorta los valores a rangos sanos.
    /// Lo usa `murderbot-web` (main.rs:719,758,2156).
    pub fn sanitize(&mut self) {
        self.preset = self.preset.clamp(1, 8);
        self.por_vuelta = self.por_vuelta.clamp(1, 15);
        self.reserva_marchas = self.reserva_marchas.clamp(0, 4);
        if self.max_segundos == 0 {
            self.max_segundos = ENFORCED_RALLY_MAX_SECONDS;
        } else {
            self.max_segundos = self.max_segundos.min(ENFORCED_RALLY_MAX_SECONDS);
        }
        if !matches!(
            self.tropa_t1.as_str(),
            "Caballo 1" | "Arquero 1" | "Terrestre 1"
        ) {
            self.tropa_t1 = "Caballo 1".into();
        }
        let modo = self.modo_seleccion.trim().to_ascii_lowercase();
        self.modo_seleccion = if modo == "manual" {
            "manual".into()
        } else {
            "preset".into()
        };
        self.configuracion_militar = match self.configuracion_militar.trim().to_ascii_lowercase().as_str() {
            "tierra" => "tierra".into(),
            "arqueros" => "arqueros".into(),
            "asedio" => "asedio".into(),
            _ => "caballeria".into(),
        };
        self.configuracion_servicio = match self.configuracion_servicio.trim().to_ascii_lowercase().as_str() {
            "recoleccion" => "recoleccion".into(),
            "ayuda" => "ayuda".into(),
            "entrenamiento" => "entrenamiento".into(),
            "escudo" => "escudo".into(),
            _ => "estamina".into(),
        };
        let fb = self.fallback_sin_general.trim().to_ascii_lowercase();
        self.fallback_sin_general = if fb == "favorito" {
            "favorito".into()
        } else {
            "sin_general".into()
        };
        self.general_principal_union = self.general_principal_union.trim().to_string();
        self.general_asistente_union = self.general_asistente_union.trim().to_string();
    }

    /// RECONSTRUIDO (pass 3): resumen en español de los generales de
    /// unión, p. ej. "Principal: Nathan Green · Asistente: Baibars ·
    /// Si falta: sin general". Lo usa `murderbot-web` (main.rs:2687).
    pub fn describe_join_generals_es(&self) -> String {
        let principal = self.general_principal_union.trim();
        let asistente = self.general_asistente_union.trim();
        let mut parts: Vec<String> = Vec::new();
        if !principal.is_empty() {
            parts.push(format!("Principal: {principal}"));
        }
        if !asistente.is_empty() {
            parts.push(format!("Asistente: {asistente}"));
        }
        if self.usar_generales_favoritos {
            parts.push("Favoritos: sí".into());
        }
        if parts.is_empty() {
            return "Sin generales configurados".into();
        }
        let falta = if self.join_fallback_is_favorite() {
            "favorito libre"
        } else {
            "sin general"
        };
        parts.push(format!("Si falta: {falta}"));
        parts.join(" · ")
    }

    /// Máximo de segundos efectivo para unirse (nunca más de 300 s: los
    /// rallies de 5 minutos son el máximo permitido).
    pub fn effective_max_segundos(&self) -> u32 {
        if self.max_segundos == 0 {
            ENFORCED_RALLY_MAX_SECONDS
        } else {
            self.max_segundos.min(ENFORCED_RALLY_MAX_SECONDS)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all="snake_case")]
pub enum SearchOrigin { Alianza, Buscador }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchZone {
    pub origen: SearchOrigin,
    pub x: i32,
    pub y: i32,
    pub radio_km: u16,
}

impl SearchZone {
    pub fn valid(&self) -> bool {
        (0..=1200).contains(&self.x) && (0..=1200).contains(&self.y)
            && (1..=1200).contains(&self.radio_km)
    }
    pub fn contains(&self, x:i32, y:i32) -> bool {
        self.valid() && (0..=1200).contains(&x) && (0..=1200).contains(&y)
            && (x-self.x).pow(2)+(y-self.y).pow(2) <= i32::from(self.radio_km).pow(2)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BossHuntTask {
    pub activa: bool,
    pub modo: String,        // "rally" | "solo"
    pub rally_minutos: u16,  // 5 | 10 | 30 | 60
    pub preset: u8,
    pub reserva_estamina: u32,
    pub max_swipes: u8,
    pub hive_x: Option<i32>,
    pub hive_y: Option<i32>,
    pub radio_alianza: i32,
    #[serde(default)]
    pub zona_busqueda: Option<SearchZone>,
    pub jefes: Vec<String>,
    /// Dónde avisar de un vikingo: colectivo y/o alianza.
    /// El tipo vive en `vikings.rs` (`Destinations`); `models` lo referencia
    /// para no duplicarlo.
    #[serde(default)]
    pub avisos_vikingos: crate::vikings::Destinations,
    /// Tropas configuradas para matar en rallies, por jefe o por grupo
    /// ("ymir", "cerberus", "grupo:evento_rotativo", ...).
    #[serde(default)]
    pub tropas_matar: HashMap<String, KillRallyTroopRule>,
    /// Formaciones del setter por jefe (clave = id del jefe).
    /// RECONSTRUIDO (pass 3): lo usa `murderbot-web` (main.rs:1599,1615,2693).
    #[serde(default)]
    pub formaciones: HashMap<String, SetterFormation>,
    #[serde(default)]
    pub maximos_marcha: HashMap<String,u32>,
    #[serde(default)]
    pub pan_automatico: std::collections::BTreeSet<String>,
}

impl Default for BossHuntTask {
    fn default() -> Self {
        Self {
            activa: false,
            modo: "rally".into(),
            rally_minutos: 5,
            preset: 1,
            reserva_estamina: 200,
            max_swipes: 6,
            hive_x: None,
            hive_y: None,
            radio_alianza: 50,
            zona_busqueda: None,
            jefes: vec![
                "ymir".into(),
                "cerberus".into(),
                "hydra".into(),
                "bayard".into(),
                "pan".into(),
                "viking".into(),
            ],
            avisos_vikingos: crate::vikings::Destinations::default(),
            tropas_matar: HashMap::new(),
            formaciones: HashMap::new(),
            maximos_marcha: HashMap::new(),
            pan_automatico: Default::default(),
        }
    }
}

impl BossHuntTask {
    pub fn march_key(n:u8)->String {format!("marcha_{n}")}
    pub fn march_slot(key:&str)->bool {(1..=6).any(|n|Self::march_key(n)==key)}
    pub fn pan_counter(boss: &str) -> Option<&'static str> {
        match boss {
            "pan_ranged" => Some("tierra"),
            "pan_ground" => Some("caballeria"),
            "pan_mounted" => Some("arqueros"),
            _ => None,
        }
    }

    /// The caller checks the instance's target list before selecting a march.
    pub fn setter_march(&self, boss: &str, tier: u8, power: f64, margin: f64) -> Option<(SetterFormation, u8)> {
        let counter = Self::pan_counter(boss);
        if boss == "pan" || (boss.starts_with("pan_") && (counter.is_none() || !(1..=7).contains(&tier))) {
            return None;
        }
        let custom = || {
            let f = self.formaciones.get(boss)?;
            (f.valid() && f.valid_march() && counter.is_none_or(|kind| f.tipo == kind))
                .then(|| (f.clone(), self.preset))
        };
        if counter.is_some() && !self.pan_automatico.contains(boss) {
            let (f,slot)=custom()?;
            return Some((f.sized_march(f.cantidad,power,margin)?,slot));
        }
        if counter.is_none() && !self.formaciones.keys().any(|k| Self::march_slot(k)) {
            let (f,slot)=custom()?;
            return Some((f.sized_march(f.cantidad,power,margin)?,slot));
        }
        (1..=6).filter_map(|slot| {
            let key = Self::march_key(slot);
            let f = self.formaciones.get(&key)?;
            if counter.is_some_and(|kind| f.tipo != kind) { return None }
            let limit = self.maximos_marcha.get(&key).copied().unwrap_or(f.cantidad);
            Some((f.sized_march(limit, power, margin)?, slot))
        }).min_by_key(|(f, slot)| (f.cantidad, *slot))
    }

    pub fn ranked_formation(&self,boss:&str,tier:u8,mut levels:Vec<u8>)->Option<(&SetterFormation,u8)> {
        if boss=="pan" {return None}
        let slots:Vec<_>=(1..=6).filter_map(|n|self.formaciones.get(&Self::march_key(n)).map(|f|(f,n))).collect();
        if boss.starts_with("pan_") || slots.is_empty() {
            return self.formaciones.get(boss).map(|f|(f,self.preset))
        }
        levels.sort_unstable_by(|a,b|b.cmp(a));
        levels.dedup();
        let rank=levels.iter().position(|v|*v==tier)?;
        let idx=if levels.len()==1 {0} else {(rank*(slots.len()-1)+(levels.len()-1)/2)/(levels.len()-1)};
        slots.get(idx).copied()
    }

    /// Busca la regla de tropas para un jefe: primero la regla exacta del
    /// jefe (`"ymir"`), y si no hay, la regla de su grupo
    /// (`"grupo:evento_rotativo"`, `"grupo:quincenal"`, ...). Solo devuelve
    /// reglas activas. Devuelve `(clave_usada, regla)`.
    /// RECONSTRUIDO (pass 3): recorta los valores a rangos sanos y
    /// sanea las reglas de tropas y las formaciones (quita las no
    /// válidas). Lo usa `murderbot-web` (main.rs:720,2157).
    pub fn sanitize(&mut self) {
        if !matches!(self.modo.as_str(), "rally" | "solo") {
            self.modo = "rally".into();
        }
        if !matches!(self.rally_minutos, 5 | 10 | 30 | 60) {
            self.rally_minutos = 5;
        }
        self.preset = self.preset.clamp(1, 8);
        self.max_swipes = self.max_swipes.clamp(1, 20);
        self.radio_alianza = self.radio_alianza.clamp(0, 1000);
        for rule in self.tropas_matar.values_mut() {
            rule.sanitize();
        }
        self.formaciones.retain(|k,f| if Self::march_slot(k){f.valid_march()}else{f.valid()});
    }

    pub fn resolve_kill_troop_rule(
        &self,
        canon_id: &str,
        categoria: Option<&BossCategory>,
    ) -> Option<(String, &KillRallyTroopRule)> {
        for key in self.tropas_matar.keys() {
            if key.eq_ignore_ascii_case(canon_id) {
                let rule = &self.tropas_matar[key];
                if rule.activo {
                    return Some((key.clone(), rule));
                }
            }
        }
        if let Some(cat) = categoria {
            let group_key = format!("grupo:{}", cat.snake());
            if let Some(rule) = self.tropas_matar.get(&group_key) {
                if rule.activo {
                    return Some((group_key, rule));
                }
            }
        }
        None
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GatherTask {
    pub activa: bool,
    /// Nombres de recursos (legado, lo usa `tasks::run_gather`).
    pub recursos: Vec<String>,
    /// Nivel mínimo de baldosa (legado).
    pub nivel_min: u8,
    /// Nivel máximo de baldosa (legado).
    pub nivel_max: u8,
    pub por_vuelta: u8,
    pub preset: u8,
    /// Marchas totales de la instancia.
    /// RECONSTRUIDO (pass 3): lo usa `murderbot-web` (main.rs:3588, ui.html:2360).
    pub marchas_totales: u8,
    /// Marchas reservadas para rallies.
    /// RECONSTRUIDO (pass 3): lo usa `murderbot-web` (main.rs:3588, ui.html:2361).
    pub reserva_marchas_rally: u8,
    /// General principal de recolección.
    /// RECONSTRUIDO (pass 3): lo usa `murderbot-web` (main.rs:3588,3594).
    pub general_principal: String,
    /// Sustituta si falta el general principal.
    /// RECONSTRUIDO (pass 3): lo usa `murderbot-web` (main.rs:3588,3604).
    pub sustituta_principal: String,
    /// General asistente (vacío = ninguno).
    /// RECONSTRUIDO (pass 3): lo usa `murderbot-web` (main.rs:3588).
    pub general_asistente: String,
    /// "sin_general" | "favorito".
    /// RECONSTRUIDO (pass 3): lo usa `murderbot-web` (main.rs:3588).
    pub fallback_sin_general: String,
    /// Prioridad de recursos, ids en minúsculas ("mineral", "madera"...).
    /// RECONSTRUIDO (pass 3): lo usa `murderbot-web` (main.rs:3588).
    pub prioridad_recursos: Vec<String>,
    /// "mayor_a_menor" | "menor_a_mayor".
    /// RECONSTRUIDO (pass 3): lo usa `murderbot-web` (main.rs:3588).
    pub prioridad_nivel: String,
    /// Niveles permitidos por recurso (id -> niveles 1..=18).
    /// RECONSTRUIDO (pass 3): lo usa `murderbot-web` (main.rs:3588).
    pub niveles_por_recurso: HashMap<String, Vec<u8>>,
    /// No salir a recolectar si hay prioridad de rallies.
    /// RECONSTRUIDO (pass 3): lo usa `murderbot-web` (main.rs:3588).
    pub no_interferir_rallies: bool,
    /// No salir a recolectar si la burbuja tiene menos de 3 h o hay SvS.
    /// RECONSTRUIDO (pass 3): lo usa `murderbot-web` (main.rs:3588).
    pub no_interferir_burbuja: bool,
}

impl Default for GatherTask {
    fn default() -> Self {
        let mut niveles: HashMap<String, Vec<u8>> = HashMap::new();
        for r in ["madera", "piedra", "comida", "mineral"] {
            niveles.insert(r.to_string(), (10..=18).collect());
        }
        Self {
            activa: false,
            recursos: vec!["Comida".into(), "Madera".into(), "Piedra".into(), "Hierro".into()],
            nivel_min: 1,
            nivel_max: 14,
            por_vuelta: 2,
            preset: 3,
            marchas_totales: 5,
            reserva_marchas_rally: 2,
            general_principal: "Reina Jindeok".into(),
            sustituta_principal: "Constanza I".into(),
            general_asistente: String::new(),
            fallback_sin_general: "sin_general".into(),
            prioridad_recursos: vec![
                "madera".into(),
                "piedra".into(),
                "comida".into(),
                "mineral".into(),
            ],
            prioridad_nivel: "mayor_a_menor".into(),
            niveles_por_recurso: niveles,
            no_interferir_rallies: true,
            no_interferir_burbuja: true,
        }
    }
}

impl GatherTask {
    /// RECONSTRUIDO (pass 3): resumen en español; siempre menciona al
    /// general principal (el test de `murderbot-web` exige que contenga
    /// "Reina Jindeok", main.rs:3594). Lo usa `murderbot-web`
    /// (main.rs:459,2939,2983,3016).
    pub fn summarize_es(&self) -> String {
        let gens = if self.general_asistente.trim().is_empty() {
            self.general_principal.clone()
        } else {
            format!("{} (+ {})", self.general_principal, self.general_asistente)
        };
        let marchas = self
            .por_vuelta
            .min(self.marchas_totales.saturating_sub(self.reserva_marchas_rally));
        let prio: Vec<&str> = self
            .prioridad_recursos
            .iter()
            .map(|r| match r.as_str() {
                "mineral" => "Mineral",
                "madera" => "Madera",
                "piedra" => "Piedra",
                "comida" => "Comida",
                other => other,
            })
            .collect();
        format!(
            "{} · {}/{} marchas (res. {}) · {}",
            gens, marchas, self.marchas_totales, self.reserva_marchas_rally,
            prio.join(" > ")
        )
    }

    /// RECONSTRUIDO (pass 3): recorta los valores a rangos sanos (los
    /// mismos que el editor del panel, ui.html:2360-2376,2473-2476).
    /// Lo usa `murderbot-web` (main.rs:721,2158,2928,2982,3021).
    /// No toca `activa`: eso lo decide quien llama.
    pub fn sanitize(&mut self) {
        self.marchas_totales = self.marchas_totales.clamp(1, 8);
        self.reserva_marchas_rally = self.reserva_marchas_rally.clamp(0, 7);
        self.por_vuelta = self.por_vuelta.clamp(0, 8);
        // preset 0 = automático, por eso no se sube a 1 (ui.html:2476).
        self.preset = self.preset.clamp(0, 8);
        self.general_principal = self.general_principal.trim().to_string();
        if self.general_principal.is_empty() {
            self.general_principal = "Reina Jindeok".into();
        }
        self.sustituta_principal = self.sustituta_principal.trim().to_string();
        self.general_asistente = self.general_asistente.trim().to_string();
        if self.fallback_sin_general != "favorito" {
            self.fallback_sin_general = "sin_general".into();
        }
        if self.prioridad_nivel != "menor_a_mayor" {
            self.prioridad_nivel = "mayor_a_menor".into();
        }
        const DEF_PRIO: [&str; 4] = ["madera", "piedra", "comida", "mineral"];
        self.prioridad_recursos.retain(|r| DEF_PRIO.contains(&r.as_str()));
        self.prioridad_recursos.dedup();
        for r in DEF_PRIO {
            if !self.prioridad_recursos.iter().any(|x| x == r) {
                self.prioridad_recursos.push(r.into());
            }
        }
        for r in DEF_PRIO {
            let lvls = self
                .niveles_por_recurso
                .entry(r.to_string())
                .or_insert_with(|| (10..=18).collect());
            lvls.retain(|&n| (1..=18).contains(&n));
            lvls.sort_unstable();
            lvls.dedup();
            if lvls.is_empty() {
                // Lista vacía explícita = sin niveles; se restaura el
                // valor por defecto 10-18 para que la simulación pueda
                // planificar algo (mejor estimación, ver INFORME3).
                *lvls = (10..=18).collect();
            }
        }
        self.recursos.retain(|r| !r.trim().is_empty());
        if self.recursos.is_empty() {
            self.recursos = vec!["Comida".into(), "Madera".into(), "Piedra".into(), "Hierro".into()];
        }
        self.nivel_min = self.nivel_min.clamp(1, 18);
        self.nivel_max = self.nivel_max.clamp(self.nivel_min, 18);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShieldTask {
    pub activa: bool,
    pub tipo: String, // "8h" | "24h" | "3d"
    pub horas_antes: f64,
    pub max_gemas: u32,
    pub cada_minutos: u32,
}

impl Default for ShieldTask {
    fn default() -> Self {
        Self {
            activa: true,
            tipo: "24h".into(),
            horas_antes: 3.0,
            max_gemas: 10000,
            cada_minutos: 20,
        }
    }
}

impl ShieldTask {
    /// RECONSTRUIDO (pass 3): recorta los valores a rangos sanos.
    /// Lo usa `murderbot-web` (main.rs:718).
    pub fn sanitize(&mut self) {
        if !matches!(self.tipo.as_str(), "8h" | "24h" | "3d") {
            self.tipo = "24h".into();
        }
        self.horas_antes = self.horas_antes.clamp(0.5, 24.0);
        self.max_gemas = self.max_gemas.clamp(0, 100_000);
        self.cada_minutos = self.cada_minutos.clamp(1, 1440);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StaminaTask {
    pub activa: bool,
    pub cada_minutos: u32,
    pub minimo_pct: u8,
}

impl Default for StaminaTask {
    fn default() -> Self {
        Self {
            activa: true,
            cada_minutos: 15,
            minimo_pct: 30,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrainTask {
    pub activa: bool,
    pub meta_caballos: u64,
    pub por_tanda: u32,
    pub max_ciclos: u32,
    pub cada_horas: f64,
    pub caballos_hechos: u64,
}

impl Default for TrainTask {
    fn default() -> Self {
        Self {
            activa: false,
            meta_caballos: 0,
            por_tanda: 16000,
            max_ciclos: 50,
            cada_horas: 2.0,
            caballos_hechos: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketTask {
    pub activa: bool,
    pub max_gemas_dia: u32,
    pub cada_horas: f64,
    /// Interruptor maestro de compras en el mercado negro. Sin esto en true
    /// NO se compra nada, aunque `activa` sea true (seguridad anti-gemas).
    #[serde(default)]
    pub compras_activas: bool,
    /// Si es true, solo se compra con recursos (nunca con gemas).
    #[serde(default = "default_true")]
    pub solo_con_recursos: bool,
    /// Artículos marcados para comprar (id -> marcado). Solo los marcados
    /// con true se pueden comprar.
    #[serde(default)]
    pub articulos: HashMap<String, bool>,
}

fn default_true() -> bool {
    true
}

impl Default for MarketTask {
    fn default() -> Self {
        Self {
            activa: false,
            max_gemas_dia: 2000,
            cada_horas: 2.0,
            compras_activas: false,
            solo_con_recursos: true,
            articulos: HashMap::new(),
        }
    }
}

impl MarketTask {
    /// true solo si la tarea está activa, las compras están activadas Y hay
    /// al menos un artículo marcado. En cualquier otro caso NO se compra.
    pub fn puede_ejecutar_compras(&self) -> bool {
        self.activa && self.compras_activas && !self.articulos_marcados().is_empty()
    }

    /// RECONSTRUIDO (pass 3): recorta los valores a rangos sanos; sin
    /// compras activas, la tarea queda desactivada (seguridad anti-gemas).
    /// Lo usa `murderbot-web` (main.rs:722,2159,2184).
    pub fn sanitize(&mut self) {
        self.max_gemas_dia = self.max_gemas_dia.clamp(0, 2_000_000);
        self.cada_horas = self.cada_horas.clamp(0.5, 24.0);
        // NO se toca `activa` ni `compras_activas`: `murderbot-web`
        // (main.rs:722-724,2184-2189) pone `activa` a partir de
        // `compras_activas` DESPUÉS de llamar a sanitize().
    }

    pub fn articulos_marcados(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .articulos
            .iter()
            .filter(|(_, &v)| v)
            .map(|(k, _)| k.clone())
            .collect();
        out.sort();
        out
    }

    /// true solo si se puede comprar en general y este artículo está marcado.
    pub fn puede_comprar_articulo(&self, articulo: &str) -> bool {
        self.puede_ejecutar_compras()
            && self.articulos.get(articulo).copied().unwrap_or(false)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeriodicTask {
    pub activa: bool,
    pub cada_horas: f64,
    #[serde(default)]
    pub regalos: u32,
}

fn default_regalos_task() -> PeriodicTask {
    PeriodicTask { activa: true, cada_horas: 1.0, regalos: 0 }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountTasks {
    #[serde(default)]
    pub operaciones:crate::operations::Plan,
    pub rally: RallyTask,
    pub boss_hunt: BossHuntTask,
    pub recolectar: GatherTask,
    pub escudo: ShieldTask,
    pub estamina: StaminaTask,
    pub ayuda: PeriodicTask,
    pub diarias: PeriodicTask,
    pub recaudar: PeriodicTask,
    pub belleza: PeriodicTask,
    pub entrenar: TrainTask,
    pub mercado: MarketTask,
    pub cofres: PeriodicTask,
    pub ruleta: PeriodicTask,
    /// 14. Recoger puntos rojos / regalos (ciudadanos, "?", regalo del castillo,
    /// eventos como Santa Claus). `#[serde(default = "default_regalos_task")]`
    /// so pre-existing saved stores without this field still load.
    /// NOTE: plain `#[serde(default)]` does NOT work here — PeriodicTask has
    /// no Default impl, so that form fails to compile.
    #[serde(default = "default_regalos_task")]
    pub regalos: PeriodicTask,
}

impl Default for AccountTasks {
    fn default() -> Self {
        Self {
            operaciones:Default::default(),
            rally: RallyTask::default(),
            boss_hunt: BossHuntTask::default(),
            recolectar: GatherTask::default(),
            escudo: ShieldTask::default(),
            estamina: StaminaTask::default(),
            ayuda: PeriodicTask { activa: true, cada_horas: 0.5, regalos: 0 },
            diarias: PeriodicTask { activa: true, cada_horas: 4.0, regalos: 0 },
            recaudar: PeriodicTask { activa: true, cada_horas: 6.0, regalos: 0 },
            belleza: PeriodicTask { activa: true, cada_horas: 12.0, regalos: 15 },
            entrenar: TrainTask::default(),
            mercado: MarketTask::default(),
            cofres: PeriodicTask { activa: false, cada_horas: 6.0, regalos: 0 },
            ruleta: PeriodicTask { activa: false, cada_horas: 6.0, regalos: 0 },
            // New gift task: on by default, checked once an hour. The inner
            // `regalos` field is the (unused) PeriodicTask gift counter kept
            // for serde compatibility with the other periodic tasks.
            regalos: PeriodicTask { activa: true, cada_horas: 1.0, regalos: 0 },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountConfig {
    pub id: String,
    pub nombre: String,
    pub device: String,
    pub puerto: u16,
    pub rol: RoleProfile,
    pub evony_pkg: String,
    pub width: u32,
    pub height: u32,
    pub modo: String, // "rally" | "recolectar" | "jefes" | "ninguno"
    pub corriendo: bool,
    pub tareas: AccountTasks,
    /// Rol dentro del colectivo: Scout (busca), Setter (inicia rallies),
    /// Joiner (se une). Por defecto Joiner.
    #[serde(default)]
    pub rally_role: InstanceRole,
    /// Capacidades combinables de la instancia (buscar, iniciar T1, iniciar
    /// con tropas, unirse rápido, poder de marcha, presets...).
    #[serde(default)]
    pub capabilities: InstanceCapabilities,
    /// Colectivo al que pertenece (None = sin asignar).
    #[serde(default)]
    pub collective_id: Option<String>,
    /// Clave local del colectivo (nunca sale del PC).
    #[serde(default)]
    pub collective_key: String,
    /// Servidor de la cuenta (p. ej. "239", "397").
    #[serde(default)]
    pub server_id: String,
    /// Selección de jefes antigua (una sola lista). Se migró a las dos
    /// listas de abajo; se conserva para no perder cuentas guardadas.
    #[serde(default)]
    pub seleccion_jefes: InstanceBossSelection,
    /// Lista A: jefes a los que la instancia se UNE en rallies.
    #[serde(default)]
    pub seleccion_jefes_unirse: InstanceBossSelection,
    /// Lista B: jefes que la instancia MATA / inicia en rallies (autosetter).
    #[serde(default)]
    pub seleccion_jefes_setter: InstanceBossSelection,
    /// true cuando la migración a las dos listas ya se hizo.
    #[serde(default)]
    pub listas_jefes_migradas: bool,
    /// Cuándo se actualizó el perfil por última vez (marca de tiempo).
    #[serde(default)]
    pub perfil_actualizado_en: String,
}

impl Default for AccountConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            nombre: String::new(),
            device: "127.0.0.1:5555".into(),
            puerto: 5555,
            rol: RoleProfile::Farm,
            evony_pkg: "com.topgamesinc.evony".into(),
            width: 540,
            height: 960,
            modo: "rally".into(),
            corriendo: false,
            tareas: AccountTasks::default(),
            rally_role: InstanceRole::Joiner,
            capabilities: InstanceCapabilities::default(),
            collective_id: None,
            collective_key: String::new(),
            server_id: String::new(),
            seleccion_jefes: InstanceBossSelection::default(),
            seleccion_jefes_unirse: InstanceBossSelection::default(),
            seleccion_jefes_setter: InstanceBossSelection::default(),
            listas_jefes_migradas: false,
            perfil_actualizado_en: String::new(),
        }
    }
}

impl AccountConfig {
    /// Selección de jefes para una lista (`Unirse` = Lista A, `Autosetter` =
    /// Lista B). Si la cuenta aún no migró a las dos listas, devuelve la
    /// selección antigua única, para no romper cuentas guardadas.
    pub fn boss_selection_for(&self, kind: BossListKind) -> &InstanceBossSelection {
        if !self.listas_jefes_migradas {
            return &self.seleccion_jefes;
        }
        match kind {
            BossListKind::Unirse => &self.seleccion_jefes_unirse,
            BossListKind::Autosetter => &self.seleccion_jefes_setter,
        }
    }

    /// Versión mutable de `boss_selection_for`. Si la cuenta aún no migró a las
    /// dos listas, migra primero para que Unirse y Autosetter no se pisen entre sí.
    pub fn boss_selection_mut(&mut self, kind: BossListKind) -> &mut InstanceBossSelection {
        self.migrate_boss_lists();
        match kind {
            BossListKind::Unirse => &mut self.seleccion_jefes_unirse,
            BossListKind::Autosetter => &mut self.seleccion_jefes_setter,
        }
    }

    /// RECONSTRUIDO (pass 3): marca la fecha de actualización del
    /// perfil con la hora actual (segundos unix, como texto).
    /// Lo usa `murderbot-web` en muchos sitios (main.rs:734,1365,...).
    pub fn touch_profile_saved_at(&mut self) {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.perfil_actualizado_en = secs.to_string();
    }

    /// RECONSTRUIDO (pass 3): migra las reglas antiguas de Hidra
    /// ("hydra_medium" / "hydra_legendary") a la regla única "hydra"
    /// en las tres selecciones. Lo usa `murderbot-web` (main.rs:1956).
    /// Devuelve true si cambió algo.
    pub fn migrate_variant_bosses(&mut self) -> bool {
        let mut changed = false;
        changed |= migrate_boss_selection_variants(&mut self.seleccion_jefes);
        changed |=
            migrate_boss_selection_variants(&mut self.seleccion_jefes_unirse);
        changed |=
            migrate_boss_selection_variants(&mut self.seleccion_jefes_setter);
        changed
    }

    /// Migra la selección antigua única a las DOS listas (A y B, con la
    /// misma copia en ambas). Devuelve false si ya estaba migrada.
    pub fn migrate_boss_lists(&mut self) -> bool {
        if self.listas_jefes_migradas {
            return false;
        }
        self.seleccion_jefes_unirse = self.seleccion_jefes.clone();
        self.seleccion_jefes_setter = self.seleccion_jefes.clone();
        self.listas_jefes_migradas = true;
        true
    }

    /// Apply opinionated role preset so switching roles reconfigures tasks in 1 click.
    pub fn apply_role_preset(&mut self, role: RoleProfile) {
        self.rol = role.clone();
        match role {
            RoleProfile::Main => {
                self.modo = "jefes".into();
                self.tareas.rally.activa = true;
                self.tareas.boss_hunt.activa = true;
                self.tareas.boss_hunt.modo = "rally".into();
                self.tareas.recolectar.activa = false;
                self.tareas.escudo.activa = true;
                self.tareas.estamina.activa = true;
                self.tareas.ayuda.activa = true;
                self.tareas.diarias.activa = true;
            }
            RoleProfile::RallySetter => {
                self.modo = "jefes".into();
                self.tareas.boss_hunt.activa = true;
                self.tareas.boss_hunt.modo = "rally".into();
                self.tareas.boss_hunt.radio_alianza = 50;
                self.tareas.rally.activa = true;
                self.tareas.recolectar.activa = false;
                self.tareas.escudo.activa = true;
                self.tareas.estamina.activa = true;
            }
            RoleProfile::Farm => {
                self.modo = "rally".into();
                self.tareas.rally.activa = true;
                self.tareas.boss_hunt.activa = false;
                self.tareas.recolectar.activa = false;
                self.tareas.escudo.activa = true;
                self.tareas.estamina.activa = true;
                self.tareas.ayuda.activa = true;
                self.tareas.diarias.activa = true;
                self.tareas.recaudar.activa = true;
                self.tareas.belleza.activa = true;
                self.tareas.regalos.activa = true;
            }
            RoleProfile::Gatherer => {
                self.modo = "recolectar".into();
                self.tareas.recolectar.activa = true;
                self.tareas.rally.activa = false;
                self.tareas.boss_hunt.activa = false;
                self.tareas.escudo.activa = true;
                self.tareas.ayuda.activa = true;
            }
            RoleProfile::Trainer => {
                self.modo = "rally".into();
                self.tareas.entrenar.activa = true;
                self.tareas.rally.activa = true;
                self.tareas.escudo.activa = true;
            }
            RoleProfile::Custom => {}
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AccountRuntime {
    pub online: bool,
    pub evony_up: bool,
    pub estado: String,
    pub screen: String,
    pub resolution: String,
    pub shield: String,
    pub shield_hours: Option<f64>,
    pub desconectada: bool,
    pub rallies_hoy: u32,
    pub rallies_total: u32,
    pub jefes_hoy: u32,
    #[serde(default)] pub jefes_total:u32,
    #[serde(default)] pub oro_hoy:u32,
    #[serde(default)] pub estamina_actual:Option<(u32,u32)>,
    pub recolec_hoy: u32,
    #[serde(default)]
    pub regalos_hoy: u32,
    /// RECONSTRUIDO (pass 3): fin de la burbuja en unix (segundos).
    /// Lo leen `murderbot-web` (main.rs:425, viewer.rs:36) y lo escribe
    /// `probe_account` / `scan_shield` en engine.rs.
    #[serde(default)]
    pub shield_until: Option<i64>,
    pub activo_seg: u64,
    pub started_at: Option<i64>,
    pub last_action: String,
    pub updated_at: String,
    pub ocr_preview: Vec<String>,
    pub contadores: HashMap<String, u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub hora: String,
    pub cuenta: String,
    pub msg: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedStore {
    pub config: GlobalConfig,
    pub instancias: Vec<AccountConfig>,
    #[serde(default)]
    pub colectivos: Vec<crate::collectives::CollectiveConfig>,
    /// Perfil preestablecido de jefes / perfil completo guardado en disco.
    #[serde(default)]
    pub seleccion_jefes_preestablecida: Option<BossSelectionPreset>,
}

// ===========================================================================
// RECONSTRUCCIÓN — definiciones que faltaban y que usan los archivos intactos
// (collectives.rs, rally_manual.rs, vikings.rs). Inferidas de sus usos.
// Las marcadas con `RECONSTRUIDO (mejor estimación)` no se pudieron
// recuperar con exactitud del original: revisa el INFORME.md.
// ===========================================================================

/// Los rallies duran SIEMPRE 5 minutos (lo imponen `collectives.rs` y
/// `rally_manual.rs`: cualquier rally de 10/30/60 min se rechaza).
pub const ENFORCED_RALLY_MINUTES: u16 = 5;
/// Lo mismo en segundos: 5 minutos = 300 segundos.
pub const ENFORCED_RALLY_MAX_SECONDS: u32 = 300;

/// Rol de una instancia dentro de su colectivo.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InstanceRole {
    /// Busca jefes en el mapa y los encola (p. ej. TOM Jr).
    Scout,
    /// Inicia los rallies (p. ej. SANMAN CHEFI).
    Setter,
    /// Se une a los rallies (el resto de cuentas).
    Joiner,
    /// Instancia desactivada (no hace nada).
    /// RECONSTRUIDO (pass 3): `murderbot-web` (main.rs:1273) dice que
    /// "disabled" es un rol válido, y `collectives.rs` habla de
    /// "Scout / Setter / Joiner / Disabled".
    Disabled,
}

impl Default for InstanceRole {
    fn default() -> Self {
        Self::Joiner
    }
}

impl InstanceRole {
    /// RECONSTRUIDO (pass 3): parsea "scout" | "setter" | "joiner" |
    /// "disabled" (y "desactivada"/"desactivado"). Lo usa `murderbot-web`
    /// (main.rs:1268). Devuelve None si no reconoce el texto.
    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "scout" | "buscador" | "buscar" => Some(Self::Scout),
            "setter" | "iniciador" | "iniciar" => Some(Self::Setter),
            "joiner" | "unirse" | "unidor" => Some(Self::Joiner),
            "disabled" | "desactivada" | "desactivado" | "desactivar" => {
                Some(Self::Disabled)
            }
            _ => None,
        }
    }

    /// Etiqueta en español para el panel.
    pub fn label_es(&self) -> &'static str {
        match self {
            Self::Scout => "Buscadora",
            Self::Setter => "Iniciadora",
            Self::Joiner => "Se une",
            Self::Disabled => "Desactivada",
        }
    }
}

/// Capacidades combinables de una instancia: qué puede hacer y con cuánto
/// poder. Los campos se infirieron de los literales de los tests de
/// `collectives.rs` (que construyen el struct campo a campo con
/// `..Default::default()`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct InstanceCapabilities {
    /// Puede buscar jefes en el mapa.
    pub buscar_jefes: bool,
    /// Puede iniciar rallies con 1 tropa T1 + general T1 (opción A).
    pub iniciar_rally_t1: bool,
    /// Puede iniciar rallies con sus propias tropas (opción B).
    pub iniciar_rally_tropas: bool,
    /// Puede unirse rápido a rallies.
    pub unirse_rapido: bool,
    /// Si es true, la instancia está desactivada y no hace nada.
    pub desactivada: bool,
    /// General T1 para la opción A (p. ej. "Nathan Green").
    pub general_t1: String,
    /// Preset para la opción A (1..=8), si está fijado.
    pub preset_t1: Option<u8>,
    /// Preset para la opción B (1..=8), si está fijado.
    pub preset_tropas: Option<u8>,
    /// Poder de marcha de la instancia en millones (M).
    pub poder_marcha_m: f64,
    /// Poder por preset en millones (slot 1..=8 -> M).
    pub poder_presets_m: HashMap<u8, f64>,
}

impl Default for InstanceCapabilities {
    fn default() -> Self {
        Self {
            buscar_jefes: false,
            iniciar_rally_t1: false,
            iniciar_rally_tropas: false,
            unirse_rapido: false,
            desactivada: false,
            general_t1: String::new(),
            preset_t1: None,
            preset_tropas: None,
            poder_marcha_m: 0.0,
            poder_presets_m: HashMap::new(),
        }
    }
}

impl InstanceCapabilities {
    /// Capacidades por defecto según el rol antiguo de la instancia.
    /// RECONSTRUIDO (mejor estimación): los tests siempre sobrescriben las
    /// capacidades después de llamar a esto, así que el original exacto no
    /// se pudo inferir; estos valores son los más coherentes con el uso.
    pub fn from_legacy_role(role: &InstanceRole) -> Self {
        match role {
            InstanceRole::Scout => Self {
                buscar_jefes: true,
                ..Default::default()
            },
            InstanceRole::Setter => Self {
                buscar_jefes: true,
                iniciar_rally_t1: true,
                iniciar_rally_tropas: true,
                unirse_rapido: true,
                ..Default::default()
            },
            InstanceRole::Joiner => Self {
                unirse_rapido: true,
                ..Default::default()
            },
            InstanceRole::Disabled => Self {
                desactivada: true,
                ..Default::default()
            },
        }
    }

    /// Puede unirse a rallies (y no está desactivada).
    pub fn can_join(&self) -> bool {
        self.unirse_rapido && !self.desactivada
    }

    /// Puede iniciar rallies con 1 tropa T1 (y no está desactivada).
    pub fn can_start_t1(&self) -> bool {
        self.iniciar_rally_t1 && !self.desactivada
    }

    /// Puede iniciar rallies con tropas propias (y no está desactivada).
    pub fn can_start_troops(&self) -> bool {
        self.iniciar_rally_tropas && !self.desactivada
    }

    /// RECONSTRUIDO (pass 3): puede buscar jefes en el mapa.
    /// Lo usa `murderbot-web` (main.rs:1599,2369,2520,2574,2624,2648).
    pub fn can_scout(&self) -> bool {
        self.buscar_jefes && !self.desactivada
    }

    /// RECONSTRUIDO (pass 3): puede iniciar rallies de algún modo
    /// (con T1 o con tropas propias). Lo usa `murderbot-web`
    /// (main.rs:2378,2574,2590,2648,2717).
    pub fn can_start_any(&self) -> bool {
        (self.iniciar_rally_t1 || self.iniciar_rally_tropas) && !self.desactivada
    }

    /// RECONSTRUIDO (pass 3): rol que resume estas capacidades.
    /// Lo usa `murderbot-web` (main.rs:1313). Desactivada -> Disabled;
    /// si puede iniciar -> Setter; si puede buscar -> Scout; si no,
    /// Joiner.
    pub fn summary_role(&self) -> InstanceRole {
        if self.desactivada {
            InstanceRole::Disabled
        } else if self.iniciar_rally_t1 || self.iniciar_rally_tropas {
            InstanceRole::Setter
        } else if self.buscar_jefes {
            InstanceRole::Scout
        } else {
            InstanceRole::Joiner
        }
    }

    /// RECONSTRUIDO (pass 3): descripción en español de las funciones,
    /// p. ej. "Buscar jefes · Iniciar rally T1 · Unirse rápido".
    /// Lo usa `murderbot-web` (main.rs:1376,2676).
    pub fn describe_es(&self) -> String {
        if self.desactivada {
            return "Desactivada".into();
        }
        let mut parts: Vec<&str> = Vec::new();
        if self.buscar_jefes {
            parts.push("Buscar jefes");
        }
        if self.iniciar_rally_t1 {
            parts.push("Iniciar rally T1");
        }
        if self.iniciar_rally_tropas {
            parts.push("Iniciar rally con tropas");
        }
        if self.unirse_rapido {
            parts.push("Unirse rápido");
        }
        if parts.is_empty() {
            return "Sin funciones".into();
        }
        parts.join(" · ")
    }
}

/// Las dos listas independientes de jefes por instancia.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BossListKind {
    /// Lista A: jefes a los que la instancia se UNE en rallies.
    Unirse,
    /// Lista B: jefes que la instancia MATA / inicia en rallies (autosetter).
    Autosetter,
}

impl Default for BossListKind {
    fn default() -> Self {
        Self::Unirse
    }
}

impl BossListKind {
    /// RECONSTRUIDO (pass 3): parsea "unirse" | "autosetter" | "matar"
    /// (y "join"/"setter"). Lo usa `murderbot-web` (main.rs:1632,1692,
    /// 1693,1751,1803,2035). Devuelve None si no reconoce el texto.
    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "unirse" | "join" | "unirse_a_rallies" | "lista_a" => Some(Self::Unirse),
            "autosetter" | "matar" | "matar_en_rallies" | "setter"
            | "lista_b" => Some(Self::Autosetter),
            _ => None,
        }
    }

    /// Etiqueta en español para el panel ("Unirse" / "Matar en rallies").
    pub fn label_es(&self) -> &'static str {
        match self {
            Self::Unirse => "Unirse",
            Self::Autosetter => "Matar en rallies",
        }
    }
}

/// Categoría de un jefe en el catálogo (para agrupar en el panel y para las
/// reglas de tropas por grupo, p. ej. `"grupo:evento_rotativo"`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BossCategory {
    EventoRotativo,
    Quincenal,
    FinSemana,
    TemporadaEspecial,
    Vikingo,
    NormalMapa,
}

impl Default for BossCategory {
    fn default() -> Self {
        Self::NormalMapa
    }
}

impl BossCategory {
    /// Nombre en minúsculas con guiones bajos, como se usa en las claves
    /// de reglas por grupo (`"grupo:evento_rotativo"`).
    pub fn snake(&self) -> &'static str {
        match self {
            Self::EventoRotativo => "evento_rotativo",
            Self::Quincenal => "quincenal",
            Self::FinSemana => "fin_semana",
            Self::TemporadaEspecial => "temporada_especial",
            Self::Vikingo => "vikingo",
            Self::NormalMapa => "normal_mapa",
        }
    }
}

/// Regla de dificultad de vikingo dentro de la regla de un jefe: qué niveles
/// y con qué poder se aceptan para una dificultad (fácil / normal / difícil).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct VikingDifficultyRule {
    pub activo: bool,
    pub nivel_min: u8,
    pub nivel_max: u8,
    /// Niveles marcados uno a uno (vacío = usar el rango nivel_min..=nivel_max).
    pub niveles_activos: Vec<u8>,
    /// Poder mínimo del vikingo en millones (0 = sin mínimo).
    pub poder_min_m: u32,
    /// Poder máximo del vikingo en millones (0 = sin máximo).
    pub poder_max_m: u32,
}

impl Default for VikingDifficultyRule {
    fn default() -> Self {
        Self {
            activo: false,
            nivel_min: 1,
            nivel_max: 50,
            niveles_activos: Vec::new(),
            poder_min_m: 0,
            poder_max_m: 0,
        }
    }
}

/// Regla por jefe dentro de la selección de una instancia: si está activo,
/// qué rango de niveles y qué niveles marcados acepta, y (para vikingos)
/// las reglas por dificultad.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BossInstanceRule {
    pub activo: bool,
    pub nivel_min: u8,
    pub nivel_max: u8,
    /// Niveles marcados uno a uno (vacío = usar el rango nivel_min..=nivel_max).
    pub niveles_activos: Vec<u8>,
    /// Reglas por dificultad, solo para jefes con dificultad (vikingos).
    /// Claves: "facil" | "normal" | "dificil" (y sus alias).
    pub dificultades: HashMap<String, VikingDifficultyRule>,
}

impl Default for BossInstanceRule {
    fn default() -> Self {
        Self {
            activo: false,
            nivel_min: 1,
            nivel_max: 50,
            niveles_activos: Vec::new(),
            dificultades: HashMap::new(),
        }
    }
}

/// Selección de jefes de UNA instancia (una lista: A o B).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct InstanceBossSelection {
    /// true = esta instancia tiene su propia selección (no hereda la del colectivo).
    pub personalizada: bool,
    /// Reglas por jefe (clave = id del jefe en minúsculas, p. ej. "ymir").
    pub reglas: HashMap<String, BossInstanceRule>,
    /// Entidades marcadas en el buscador de entidades (id -> marcada).
    pub entidades: HashMap<String, bool>,
}

impl Default for InstanceBossSelection {
    fn default() -> Self {
        Self {
            personalizada: false,
            reglas: HashMap::new(),
            entidades: HashMap::new(),
        }
    }
}

/// Una entrada del catálogo editable de jefes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BossCatalogEntry {
    /// Id canónico en minúsculas (p. ej. "ymir", "lava_turtle", "pan_ranged").
    pub id: String,
    /// Nombre en español tal como se muestra (p. ej. "Tortuga de Lava").
    pub nombre_es: String,
    /// Alias que también identifican a este jefe (en minúsculas).
    pub aliases: Vec<String>,
    /// Categoría (rotativo, quincenal, fin de semana, evento, vikingo, mapa).
    pub categoria: BossCategory,
    /// Nivel máximo del jefe (p. ej. Ymir 7, Vikingo 50, Garmr 23).
    pub max_nivel: u8,
    /// Si tiene valor, el jefe es SIEMPRE de ese nivel fijo (jefes de mapa
    /// B1..B23: Minotauro B9, Garmr B23, ...).
    pub nivel_fijo: Option<u8>,
    /// true si el jefe tiene dificultades (vikingos: fácil / normal / difícil).
    pub tiene_dificultad: bool,
    /// Etiquetas de las variantes por nivel, en orden (p. ej. Hidra:
    /// ["Júnior", "Mediana", "Senior", "Legendaria", "Épica"]). Vacío = el
    /// jefe no tiene variantes con nombre.
    pub variantes_etiquetas: Vec<String>,
}

impl Default for BossCatalogEntry {
    fn default() -> Self {
        Self {
            id: String::new(),
            nombre_es: String::new(),
            aliases: Vec::new(),
            categoria: BossCategory::NormalMapa,
            max_nivel: 7,
            nivel_fijo: None,
            tiene_dificultad: false,
            variantes_etiquetas: Vec::new(),
        }
    }
}

impl BossCatalogEntry {
    /// Etiqueta de la variante de este nivel, si el jefe tiene variantes
    /// con nombre (nivel 1 = primera etiqueta, nivel 2 = segunda, ...).
    pub fn variant_label(&self, tier: u8) -> Option<&str> {
        if tier == 0 {
            return None;
        }
        self.variantes_etiquetas
            .get((tier as usize).saturating_sub(1))
            .map(String::as_str)
    }

    /// true si el jefe tiene variantes con nombre (Hidra, Cerbero, Bayard...).
    pub fn has_named_variants(&self) -> bool {
        !self.variantes_etiquetas.is_empty()
    }

    /// Resuelve el nivel a partir de un texto que nombra la variante sin
    /// número (p. ej. "Epic Hydra" -> 5, "Hidra Senior" -> 3,
    /// "Junior Hydra" -> 1). Devuelve None si el texto no nombra ninguna
    /// variante de este jefe.
    pub fn resolve_variant_tier(&self, text: &str) -> Option<u8> {
        let low = crate::i18n::normalize(text);
        // Sinónimos en inglés de cada etiqueta, para textos como "Epic Hydra".
        let synonyms: &[(&str, &str)] = &[
            ("junior", "junior"),
            ("medium", "mediana"),
            ("mediana", "mediana"),
            ("mediano", "mediano"),
            ("senior", "senior"),
            ("legendary", "legendaria"),
            ("legendaria", "legendaria"),
            ("legendario", "legendario"),
            ("epic", "epica"),
            ("epica", "epica"),
            ("epico", "epico"),
            ("excelente", "excelente"),
        ];
        for (idx, label) in self.variantes_etiquetas.iter().enumerate() {
            let norm_label = crate::i18n::normalize(label);
            if !norm_label.is_empty() && low.contains(norm_label.as_str()) {
                return Some((idx + 1) as u8);
            }
            for (word, canon) in synonyms {
                if *canon == norm_label && low.contains(word) {
                    return Some((idx + 1) as u8);
                }
            }
        }
        None
    }
}

/// Una entrada del catálogo del buscador de entidades (Papá Noel, estatuas...).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct MapEntityCatalogEntry {
    /// Id en minúsculas (p. ej. "santa_claus", "ares_statue").
    pub id: String,
    /// Nombre en español tal como se muestra.
    pub nombre_es: String,
}

impl Default for MapEntityCatalogEntry {
    fn default() -> Self {
        Self {
            id: String::new(),
            nombre_es: String::new(),
        }
    }
}

fn boss_entry(
    id: &str,
    nombre_es: &str,
    aliases: &[&str],
    categoria: BossCategory,
    max_nivel: u8,
    nivel_fijo: Option<u8>,
    tiene_dificultad: bool,
    variantes: &[&str],
) -> BossCatalogEntry {
    BossCatalogEntry {
        id: id.into(),
        nombre_es: nombre_es.into(),
        aliases: aliases.iter().map(|a| a.to_string()).collect(),
        categoria,
        max_nivel,
        nivel_fijo,
        tiene_dificultad,
        variantes_etiquetas: variantes.iter().map(|v| v.to_string()).collect(),
    }
}

/// Catálogo de jefes por defecto (45 entradas exactas: 22 de evento/rotativos/vikingos + 23 de mapa B1..B23).
pub fn default_boss_catalog() -> Vec<BossCatalogEntry> {
    vec![
        // --- Jefes rotativos / de evento / vikingos (22) ---
        boss_entry("lava_turtle", "Tortuga de Lava", &["tortuga de lava", "tortuga", "lava turtle", "turtle"], BossCategory::EventoRotativo, 7, None, false, &[]),
        boss_entry("witch", "Bruja (Witch)", &["bruja", "witch"], BossCategory::EventoRotativo, 7, None, false, &[]),
        boss_entry("golem", "Gólem", &["golem", "gólem", "giant golem"], BossCategory::EventoRotativo, 7, None, false, &[]),
        boss_entry("warlord", "Señor de la Guerra (Warlord)", &["warlord", "señor de la guerra"], BossCategory::EventoRotativo, 7, None, false, &[]),
        boss_entry(
            "hydra",
            "Hidra",
            &[
                "hidra", "hydra", "hidra junior", "hidra júnior", "junior hydra",
                "hidra mediana", "medium hydra", "hidra senior", "senior hydra",
                "hidra legendaria", "legendary hydra", "hidra epica", "hidra épica", "epic hydra",
            ],
            BossCategory::EventoRotativo,
            5,
            None,
            false,
            &["Júnior", "Mediana", "Senior", "Legendaria", "Épica"],
        ),
        boss_entry(
            "cerberus",
            "Cerbero",
            &[
                "cerbero", "cerberus", "junior cerberus", "cerbero junior",
                "medium cerberus", "cerbero mediano", "senior cerberus", "cerbero senior",
                "legendary cerberus", "cerbero legendario", "epic cerberus", "cerbero epico", "cerbero épico",
            ],
            BossCategory::EventoRotativo,
            5,
            None,
            false,
            &["Júnior", "Mediano", "Senior", "Legendario", "Épico"],
        ),
        boss_entry(
            "bayard",
            "Caballero Bayard",
            &[
                "bayard", "bayar", "bayardo", "caballero bayard", "knight bayard", "bayar knight",
                "junior bayard", "junior knight bayard", "senior bayar knight",
                "excellent bayar knight", "legendary bayar knight", "epic bayar knight",
            ],
            BossCategory::EventoRotativo,
            5,
            None,
            false,
            &["Júnior", "Senior", "Excelente", "Legendario", "Épico"],
        ),
        boss_entry("fenrir", "Fenrir", &["fenrir"], BossCategory::EventoRotativo, 3, None, false, &[]),
        boss_entry("garuda", "Garuda", &["garuda", "junior garuda", "senior garuda", "garuda junior", "garuda senior"], BossCategory::EventoRotativo, 2, None, false, &["Júnior", "Senior"]),
        boss_entry("terminator", "Exterminador (Terminator)", &["terminator", "exterminador"], BossCategory::EventoRotativo, 6, None, false, &[]),
        boss_entry("pharaoh", "Faraón (Pharaoh)", &["pharaoh", "faraon", "faraón"], BossCategory::EventoRotativo, 6, None, false, &[]),
        boss_entry("baphomet", "Bafomet (Baphomet)", &["baphomet", "bafomet"], BossCategory::EventoRotativo, 6, None, false, &[]),
        boss_entry("ymir", "Ymir (Limir)", &["ymir", "limir"], BossCategory::Quincenal, 7, None, false, &[]),
        boss_entry("pan_ranged", "Pan · Distancia (Arqueros)", &["pan distancia", "ranged pan", "pan ranged", "pan arqueros"], BossCategory::Quincenal, 7, None, false, &[]),
        boss_entry("pan_ground", "Pan · Tierra (Infantería)", &["pan tierra", "ground pan", "pan ground", "pan infanteria"], BossCategory::Quincenal, 7, None, false, &[]),
        boss_entry("pan_mounted", "Pan · Montada (Caballería)", &["pan montada", "mounted pan", "pan mounted", "pan caballeria"], BossCategory::Quincenal, 7, None, false, &[]),
        boss_entry("sphinx", "Esfinge (Sphinx)", &["esfinge", "sphinx"], BossCategory::FinSemana, 8, None, false, &[]),
        boss_entry("santa", "Papá Noel (Santa Claus)", &["papa noel", "papá noel", "santa", "santa claus"], BossCategory::TemporadaEspecial, 7, None, false, &[]),
        boss_entry("carriage", "Carruaje / Caravana de Evento", &["carruaje", "carriage", "caravana", "royal carriage"], BossCategory::TemporadaEspecial, 7, None, false, &[]),
        boss_entry("pumpkin", "Calabaza / Evento", &["pumpkin", "calabaza"], BossCategory::TemporadaEspecial, 7, None, false, &[]),
        boss_entry("world_boss", "Jefe Mundial (World Boss)", &["world boss", "jefe mundial"], BossCategory::TemporadaEspecial, 5, None, false, &[]),
        boss_entry("viking", "Vikingo", &["viking", "vikingo", "vikingos"], BossCategory::Vikingo, 50, None, true, &[]),
        // --- Jefes de mapa de nivel fijo B1..B23 (23) ---
        boss_entry("zombie", "B1 · Zombie", &["zombie", "zombi"], BossCategory::NormalMapa, 1, Some(1), false, &[]),
        boss_entry("redcap", "B2 · Redcap", &["redcap", "gorro rojo"], BossCategory::NormalMapa, 2, Some(2), false, &[]),
        boss_entry("centaur", "B3 · Centauro", &["centaur", "centauro"], BossCategory::NormalMapa, 3, Some(3), false, &[]),
        boss_entry("skeleton_dragon", "B4 · Dragón Esqueleto", &["skeleton dragon", "dragon esqueleto", "dragón esqueleto"], BossCategory::NormalMapa, 4, Some(4), false, &[]),
        boss_entry("werewolf", "B5 · Hombre Lobo", &["werewolf", "hombre lobo"], BossCategory::NormalMapa, 5, Some(5), false, &[]),
        boss_entry("manticore", "B6 · Mantícora", &["manticore", "manticora", "mantícora"], BossCategory::NormalMapa, 6, Some(6), false, &[]),
        boss_entry("yasha", "B7 · Yasha", &["yasha"], BossCategory::NormalMapa, 7, Some(7), false, &[]),
        boss_entry("peryton", "B8 · Peryton", &["peryton"], BossCategory::NormalMapa, 8, Some(8), false, &[]),
        boss_entry("minotaur", "B9 · Minotauro", &["minotaur", "minotauro"], BossCategory::NormalMapa, 9, Some(9), false, &[]),
        boss_entry("griffin", "B10 · Grifo (Griffin)", &["griffin", "grifo"], BossCategory::NormalMapa, 10, Some(10), false, &[]),
        boss_entry("ifrit", "B11 · Ifrit", &["ifrit"], BossCategory::NormalMapa, 11, Some(11), false, &[]),
        boss_entry("kamaitachi", "B12 · Kamaitachi", &["kamaitachi"], BossCategory::NormalMapa, 12, Some(12), false, &[]),
        boss_entry("fafnir", "B13 · Fafnir", &["fafnir"], BossCategory::NormalMapa, 13, Some(13), false, &[]),
        boss_entry("behemoth", "B14 · Behemoth", &["behemoth"], BossCategory::NormalMapa, 14, Some(14), false, &[]),
        boss_entry("phoenix", "B15 · Fénix (Phoenix)", &["phoenix", "fenix", "fénix"], BossCategory::NormalMapa, 15, Some(15), false, &[]),
        boss_entry("jormungandr", "B16 · Jormungandr", &["jormungandr"], BossCategory::NormalMapa, 16, Some(16), false, &[]),
        boss_entry("typhon", "B17 · Tifón (Typhon)", &["typhon", "tifon", "tifón"], BossCategory::NormalMapa, 17, Some(17), false, &[]),
        boss_entry("ammit", "B18 · Ammit", &["ammit"], BossCategory::NormalMapa, 18, Some(18), false, &[]),
        boss_entry("stymphalian_bird", "B19 · Pájaro de Estínfalo", &["stymphalian bird", "stymphalian", "pajaro de estinfalo"], BossCategory::NormalMapa, 19, Some(19), false, &[]),
        boss_entry("kraken", "B20 · Kraken", &["kraken"], BossCategory::NormalMapa, 20, Some(20), false, &[]),
        boss_entry("azazel", "B21 · Azazel", &["azazel"], BossCategory::NormalMapa, 21, Some(21), false, &[]),
        boss_entry("leviathan", "B22 · Leviatán (Leviathan)", &["leviathan", "leviatan", "leviatán"], BossCategory::NormalMapa, 22, Some(22), false, &[]),
        boss_entry("garmr", "B23 · Garmr", &["garmr"], BossCategory::NormalMapa, 23, Some(23), false, &[]),
    ]
}

/// Catálogo del buscador de entidades (13 entidades exactas).
pub fn default_entity_catalog() -> Vec<MapEntityCatalogEntry> {
    vec![
        MapEntityCatalogEntry { id: "santa_claus".into(), nombre_es: "Papá Noel (Santa Claus)".into() },
        MapEntityCatalogEntry { id: "lucky_bunny".into(), nombre_es: "Conejo de la suerte (Lucky Bunny)".into() },
        MapEntityCatalogEntry { id: "ferris_wheel".into(), nombre_es: "Noria (Ferris Wheel)".into() },
        MapEntityCatalogEntry { id: "fire_spirit".into(), nombre_es: "Espíritu de fuego (Fire Spirit)".into() },
        MapEntityCatalogEntry { id: "mysterious_witch".into(), nombre_es: "Bruja Misteriosa (Mysterious Witch)".into() },
        MapEntityCatalogEntry { id: "ares_statue".into(), nombre_es: "Estatuas de Ares (Statue of Ares)".into() },
        MapEntityCatalogEntry { id: "golden_goblin".into(), nombre_es: "Duende Dorado (Golden Goblin)".into() },
        MapEntityCatalogEntry { id: "pyramid".into(), nombre_es: "Pirámide (Pyramid)".into() },
        MapEntityCatalogEntry { id: "mysterious_relic".into(), nombre_es: "Reliquia Misteriosa (Mysterious Relic)".into() },
        MapEntityCatalogEntry { id: "royal_carriage".into(), nombre_es: "Carruaje Real (Royal Carriage)".into() },
        MapEntityCatalogEntry { id: "event_pumpkin".into(), nombre_es: "Calabaza de Evento (Pumpkin)".into() },
        MapEntityCatalogEntry { id: "barbarian_castle".into(), nombre_es: "Castillo Bárbaro (Barbarian Castle)".into() },
        MapEntityCatalogEntry { id: "treasure_box".into(), nombre_es: "Cofre del Tesoro (Treasure Box)".into() },
    ]
}

/// Migra un catálogo guardado antiguo: elimina las entradas duplicadas de
/// Hidra ("hydra_medium" y "hydra_legendary") y deja una sola Hidra con sus
/// 5 variantes y nivel máximo 5. Devuelve true si cambió algo.
pub fn migrate_boss_catalog(catalog: &mut Vec<BossCatalogEntry>) -> bool {
    let before = catalog.len();
    catalog.retain(|e| e.id != "hydra_medium" && e.id != "hydra_legendary");
    let mut changed = catalog.len() != before;
    if let Some(hydra) = catalog.iter_mut().find(|e| e.id == "hydra") {
        if hydra.max_nivel != 5 || hydra.variantes_etiquetas.is_empty() {
            hydra.max_nivel = 5;
            hydra.variantes_etiquetas = vec![
                "Júnior".into(),
                "Mediana".into(),
                "Senior".into(),
                "Legendaria".into(),
                "Épica".into(),
            ];
            changed = true;
        }
    }
    changed
}

/// Migra una selección de jefes guardada antigua: las reglas de
/// "hydra_medium" y "hydra_legendary" se funden en la regla de "hydra"
/// (niveles unidos, recortados al máximo 5 y sin duplicados). Devuelve true
/// si cambió algo.
pub fn migrate_boss_selection_variants(sel: &mut InstanceBossSelection) -> bool {
    let mut changed = false;
    let mut merged_levels: Vec<u8> = Vec::new();
    for legacy in ["hydra_medium", "hydra_legendary"] {
        if let Some(rule) = sel.reglas.remove(legacy) {
            merged_levels.extend(rule.niveles_activos);
            changed = true;
        }
    }
    if changed {
        let entry = sel.reglas.entry("hydra".into()).or_default();
        entry.activo = true;
        entry.niveles_activos.extend(merged_levels);
        entry.niveles_activos.retain(|&n| n >= 1 && n <= 5);
        entry.niveles_activos.sort_unstable();
        entry.niveles_activos.dedup();
        entry.nivel_min = entry.nivel_min.min(3).max(1);
        entry.nivel_max = 5;
    }
    changed
}

/// Regla de tropas para matar un jefe (o un grupo de jefes) en rallies.
/// Los campos se infirieron de los literales de los tests de `collectives.rs`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct KillRallyTroopRule {
    pub activo: bool,
    /// Número de caballos (montada).
    pub caballos: u32,
    /// Nivel de los caballos (10..=16).
    pub nivel_caballos: u8,
    /// Número de arqueros (distancia).
    pub arqueros: u32,
    /// Nivel de los arqueros (10..=16).
    pub nivel_arqueros: u8,
    /// Número de tropas de tierra.
    pub tierra: u32,
    /// Nivel de las tropas de tierra (10..=16).
    pub nivel_tierra: u8,
    /// Poder estimado fijado a mano en millones (None = calcularlo).
    pub poder_estimado_m: Option<f64>,
    /// General principal de la formación.
    pub general_principal: String,
    /// General asistente de la formación (vacío = sin asistente).
    pub general_asistente: String,
}

impl Default for KillRallyTroopRule {
    fn default() -> Self {
        Self {
            activo: false,
            caballos: 0,
            nivel_caballos: 10,
            arqueros: 0,
            nivel_arqueros: 10,
            tierra: 0,
            nivel_tierra: 10,
            poder_estimado_m: None,
            general_principal: String::new(),
            general_asistente: String::new(),
        }
    }
}

impl KillRallyTroopRule {
    /// Poder por tropa según su nivel (puntos de poder por soldado).
    /// RECONSTRUIDO (mejor estimación): la tabla se calibró con los
    /// comentarios de los tests — 100.000 caballos T12 ≈ 5,8M,
    /// 300.000 caballos T14 = 28,5M, 100.000 arqueros T13 = 7,5M y
    /// 50.000 tierra T12 = 2,9M (total del ejemplo: 38,9M) — y se
    /// interpoló para los demás niveles. Si el original usaba otra tabla,
    /// los poderes estimados saldrán distintos.
    fn poder_por_tropa(nivel: u8) -> f64 {
        match nivel {
            0..=9 => 25.0,
            10 => 35.0,
            11 => 45.0,
            12 => 58.0,
            13 => 75.0,
            14 => 95.0,
            15 => 120.0,
            _ => 150.0,
        }
    }

    /// Poder estimado de esta formación en millones (M). Si hay un poder
    /// fijado a mano, se usa ese; si no, se suma por tipo de tropa.
    pub fn effective_power_m(&self) -> f64 {
        if let Some(v) = self.poder_estimado_m {
            return v.max(0.0);
        }
        let total = f64::from(self.caballos) * Self::poder_por_tropa(self.nivel_caballos)
            + f64::from(self.arqueros) * Self::poder_por_tropa(self.nivel_arqueros)
            + f64::from(self.tierra) * Self::poder_por_tropa(self.nivel_tierra);
        (total / 1_000_000.0 * 10.0).round() / 10.0
    }

    /// Descripción en español, p. ej. "Caballos (Montada) T12: 100000 ·
    /// Arqueros (Distancia) T11: 50000". Solo incluye los tipos con tropas.
    pub fn describe_es(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.caballos > 0 {
            parts.push(format!("Caballos (Montada) T{}: {}", self.nivel_caballos, self.caballos));
        }
        if self.arqueros > 0 {
            parts.push(format!("Arqueros (Distancia) T{}: {}", self.nivel_arqueros, self.arqueros));
        }
        if self.tierra > 0 {
            parts.push(format!("Tierra (Terrestre) T{}: {}", self.nivel_tierra, self.tierra));
        }
        if parts.is_empty() {
            return "Sin tropas".into();
        }
        parts.join(" · ")
    }

    /// RECONSTRUIDO (pass 3): total de tropas de la regla.
    /// Lo usa `murderbot-web` (main.rs:2286): si es 0, la regla se elimina.
    pub fn total_tropas(&self) -> u32 {
        self.caballos
            .saturating_add(self.arqueros)
            .saturating_add(self.tierra)
    }

    /// true si la regla tiene alguna tropa (sin mirar `activo`).
    /// RECONSTRUIDO (pass 3): lo usa `murderbot-web` (main.rs:1876).
    pub fn has_troops(&self) -> bool {
        self.total_tropas() > 0
    }

    /// Sanea la regla: niveles recortados a 1..=16.
    pub fn sanitize(&mut self) {
        self.nivel_caballos = self.nivel_caballos.clamp(1, 16);
        self.nivel_arqueros = self.nivel_arqueros.clamp(1, 16);
        self.nivel_tierra = self.nivel_tierra.clamp(1, 16);
        if let Some(v) = self.poder_estimado_m {
            if v < 0.0 {
                self.poder_estimado_m = None;
            }
        }
    }
}

/// Formación personalizada del setter para iniciar un rally con tropas
/// exactas (tipo, nivel, cantidad y generales). La usa `rally_manual.rs`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SetterFormation {
    /// "arqueros" | "tierra" | "caballeria".
    pub tipo: String,
    /// Nivel de tropa (10..=16).
    pub nivel: u8,
    /// Cantidad exacta de tropas (1..=5.000.000).
    pub cantidad: u32,
    /// General principal (p. ej. "Elektra").
    pub principal: String,
    /// General asistente (p. ej. "Baibars").
    pub asistente: String,
}

impl Default for SetterFormation {
    fn default() -> Self {
        Self {
            tipo: "arqueros".into(),
            nivel: 10,
            cantidad: 0,
            principal: String::new(),
            asistente: String::new(),
        }
    }
}

impl SetterFormation {
    pub fn valid_march(&self)->bool {
        matches!(self.tipo.as_str(),"caballeria"|"arqueros"|"tierra")
            && (11..=16).contains(&self.nivel) && (1..=10_000_000).contains(&self.cantidad)
            && !self.principal.trim().is_empty()
            && (self.asistente.trim().is_empty() || !self.asistente.trim().eq_ignore_ascii_case(self.principal.trim()))
    }
    pub fn sized_march(&self,maximum:u32,power_m:f64,margin:f64)->Option<Self>{
        if !self.valid_march() || !(self.cantidad..=10_000_000).contains(&maximum)
            || !power_m.is_finite() || power_m<=0. || !margin.is_finite() || margin<0. {return None}
        let required=(power_m*1_000_000.0*(100.0+margin)/(100.0*KillRallyTroopRule::poder_por_tropa(self.nivel))).ceil();
        if required>maximum as f64{return None}
        let mut f=self.clone();
        f.cantidad=f.cantidad.max(required as u32);
        Some(f)
    }

    /// true solo si el tipo es conocido, el nivel está entre 10 y 16 y la
    /// cantidad entre 1 y 5.000.000 (límites confirmados por el test de
    /// `rally_manual.rs`: nivel 9 y 17 no valen, cantidad 0 y 5.000.001 no valen).
    pub fn valid(&self) -> bool {
        matches!(self.tipo.as_str(), "arqueros" | "tierra" | "caballeria")
            && (10..=16).contains(&self.nivel)
            && (1..=5_000_000).contains(&self.cantidad)
    }
}

/// Qué parte del perfil se copia al aplicar un preset a otra cuenta.
/// RECONSTRUIDO (pass 3): los campos son EXACTAMENTE los que construye
/// `murderbot-web` (main.rs:2050-2056): unirse, matar, tropas_marchas,
/// matar_rallies, mercado, farmeo.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct PresetApplyScope {
    /// Copiar la Lista A (Unirse).
    pub unirse: bool,
    /// Copiar la Lista B (Matar en rallies / Autosetter).
    pub matar: bool,
    /// Copiar la tarea de rally (marchas / preset / generales de unión).
    pub tropas_marchas: bool,
    /// Copiar las tropas para matar y las capacidades (setter).
    pub matar_rallies: bool,
    /// Copiar los artículos marcados del mercado negro (sin activar compras).
    pub mercado: bool,
    /// Copiar la recolección (farmeo).
    pub farmeo: bool,
}

impl Default for PresetApplyScope {
    fn default() -> Self {
        Self::full_profile()
    }
}

impl PresetApplyScope {
    /// Copia todo el perfil (listas, rally, tropas, mercado y farmeo).
    pub fn full_profile() -> Self {
        Self {
            unirse: true,
            matar: true,
            tropas_marchas: true,
            matar_rallies: true,
            mercado: true,
            farmeo: true,
        }
    }

    /// Solo las dos listas de jefes (nada más).
    pub fn solo_jefes() -> Self {
        Self {
            unirse: true,
            matar: true,
            tropas_marchas: false,
            matar_rallies: false,
            mercado: false,
            farmeo: false,
        }
    }
}

/// Preset capturado de una cuenta: sus dos listas de jefes, sus tareas de
/// rally / matar / mercado / farmeo y sus capacidades. Al aplicarlo a otra
/// cuenta NUNCA se copian la identidad (id, nombre, puerto), el colectivo
/// (id, clave, servidor) ni la burbuja (escudo).
///
/// RECONSTRUIDO (pass 3): los campos `unirse`, `matar`, `rally`,
/// `boss_hunt`, `mercado`, `recolectar`, `capabilities`,
/// `perfil_completo`, `origen_cuenta` y `actualizada_en` son los que lee
/// `murderbot-web` (main.rs:1867-1901, 3834-3837). Los campos
/// `seleccion_unirse` / `seleccion_setter` / `rally_preset` /
/// `rally_por_vuelta` / `tropas_matar` / `mercado_articulos` se conservan
/// como copia redundante por compatibilidad con presets guardados
/// antiguos, y `capture_from_account` los rellena igual que los nuevos.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BossSelectionPreset {
    /// Lista A (Unirse).
    pub unirse: InstanceBossSelection,
    /// Lista B (Matar en rallies / Autosetter).
    pub matar: InstanceBossSelection,
    /// Tarea de rally completa de la cuenta origen (si se capturó).
    pub rally: Option<RallyTask>,
    /// Tarea de caza de jefes completa de la cuenta origen.
    pub boss_hunt: Option<BossHuntTask>,
    /// Tarea de mercado negro completa de la cuenta origen.
    pub mercado: Option<MarketTask>,
    /// Tarea de recolección completa de la cuenta origen.
    pub recolectar: Option<GatherTask>,
    /// Capacidades de la cuenta origen.
    pub capabilities: Option<InstanceCapabilities>,
    /// true = el preset incluye el perfil completo (no solo las listas).
    pub perfil_completo: bool,
    /// Nombre de la cuenta origen.
    pub origen_cuenta: String,
    /// Cuándo se guardó el preset (segundos unix, como texto).
    pub actualizada_en: String,
    /// Copia de `unirse` con el nombre antiguo (compatibilidad).
    pub seleccion_unirse: InstanceBossSelection,
    /// Copia de `matar` con el nombre antiguo (compatibilidad).
    pub seleccion_setter: InstanceBossSelection,
    /// Preset de rally de la cuenta origen (copia de `rally.preset`).
    pub rally_preset: u8,
    /// Rallies por vuelta de la cuenta origen.
    pub rally_por_vuelta: u8,
    /// Reglas de tropas para matar (copia de `boss_hunt.tropas_matar`).
    pub tropas_matar: HashMap<String, KillRallyTroopRule>,
    /// Artículos de mercado marcados (copia de `mercado.articulos`).
    pub mercado_articulos: HashMap<String, bool>,
}

impl Default for BossSelectionPreset {
    fn default() -> Self {
        Self {
            unirse: InstanceBossSelection::default(),
            matar: InstanceBossSelection::default(),
            rally: None,
            boss_hunt: None,
            mercado: None,
            recolectar: None,
            capabilities: None,
            perfil_completo: false,
            origen_cuenta: String::new(),
            actualizada_en: String::new(),
            seleccion_unirse: InstanceBossSelection::default(),
            seleccion_setter: InstanceBossSelection::default(),
            rally_preset: 1,
            rally_por_vuelta: 10,
            tropas_matar: HashMap::new(),
            mercado_articulos: HashMap::new(),
        }
    }
}

impl BossSelectionPreset {
    /// Captura el preset de una cuenta (con sus dos listas de jefes).
    pub fn capture_from_account(
        src: &AccountConfig,
        seleccion_unirse: InstanceBossSelection,
        seleccion_setter: InstanceBossSelection,
    ) -> Self {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Self {
            unirse: seleccion_unirse.clone(),
            matar: seleccion_setter.clone(),
            rally: Some(src.tareas.rally.clone()),
            boss_hunt: Some(src.tareas.boss_hunt.clone()),
            mercado: Some(src.tareas.mercado.clone()),
            recolectar: Some(src.tareas.recolectar.clone()),
            capabilities: Some(src.capabilities.clone()),
            perfil_completo: true,
            origen_cuenta: src.nombre.clone(),
            actualizada_en: secs.to_string(),
            seleccion_unirse,
            seleccion_setter,
            rally_preset: src.tareas.rally.preset,
            rally_por_vuelta: src.tareas.rally.por_vuelta,
            tropas_matar: src.tareas.boss_hunt.tropas_matar.clone(),
            mercado_articulos: src.tareas.mercado.articulos.clone(),
        }
    }

    /// Aplica el preset a otra cuenta y devuelve los nombres de los campos
    /// copiados. Protege la identidad, el colectivo y la burbuja: esos
    /// campos NO se tocan. Las compras del mercado NO se activan: solo se
    /// copian los artículos marcados, con `activa` y `compras_activas` en
    /// false (seguridad anti-gemas). Marca `perfil_actualizado_en`.
    /// Solo se copian los bloques que el `scope` indica; con el alcance
    /// "solo jefes" (el endpoint /api/jefes-preestablecida/aplicar) solo
    /// se copian las dos listas y nada más.
    pub fn apply_to_account(
        &self,
        dst: &mut AccountConfig,
        scope: PresetApplyScope,
    ) -> Vec<&'static str> {
        // RECONSTRUIDO: el panel (`murderbot-web` main.rs:2079) guarda
        // estas secciones en un Vec<&'static str>, así que se devuelven
        // literales estáticos, no String.
        let mut copied: Vec<&'static str> = Vec::new();
        if scope.unirse {
            dst.seleccion_jefes_unirse = self.unirse.clone();
            dst.listas_jefes_migradas = true;
            copied.push("seleccion_jefes_unirse");
        }
        if scope.matar {
            dst.seleccion_jefes_setter = self.matar.clone();
            dst.listas_jefes_migradas = true;
            copied.push("seleccion_jefes_setter");
        }
        if scope.tropas_marchas {
            if let Some(r) = &self.rally {
                // Se conserva el Auto-Join nativo de la cuenta destino,
                // igual que hace `murderbot-web` en api_tareas.
                let builtin = dst.tareas.rally.use_builtin_autojoin;
                let disabled_at = dst.tareas.rally.autojoin_disabled_at;
                dst.tareas.rally = r.clone();
                dst.tareas.rally.use_builtin_autojoin = builtin;
                dst.tareas.rally.autojoin_disabled_at = disabled_at;
            } else {
                dst.tareas.rally.preset = self.rally_preset;
                dst.tareas.rally.por_vuelta = self.rally_por_vuelta;
            }
            copied.push("rally.preset");
            copied.push("rally.por_vuelta");
        }
        if scope.matar_rallies {
            if let Some(b) = &self.boss_hunt {
                dst.tareas.boss_hunt.tropas_matar = b.tropas_matar.clone();
                dst.tareas.boss_hunt.formaciones = b.formaciones.clone();
                dst.tareas.boss_hunt.maximos_marcha = b.maximos_marcha.clone();
                dst.tareas.boss_hunt.pan_automatico = b.pan_automatico.clone();
            } else {
                dst.tareas.boss_hunt.tropas_matar = self.tropas_matar.clone();
            }
            copied.push("boss_hunt.tropas_matar");
            if let Some(caps) = &self.capabilities {
                dst.capabilities = caps.clone();
                copied.push("capabilities");
            }
        }
        if scope.mercado {
            if let Some(m) = &self.mercado {
                dst.tareas.mercado.articulos = m.articulos.clone();
            } else {
                dst.tareas.mercado.articulos = self.mercado_articulos.clone();
            }
            dst.tareas.mercado.activa = false;
            dst.tareas.mercado.compras_activas = false;
            copied.push("mercado.articulos");
        }
        if scope.farmeo {
            if let Some(g) = &self.recolectar {
                dst.tareas.recolectar = g.clone();
                copied.push("recolectar");
            }
        }
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        dst.perfil_actualizado_en = secs.to_string();
        copied
    }
}

/// Catálogo del mercado negro: (id, nombre en español, categoría, ¿suele
/// costar gemas?). Lo usa `murderbot-web` (main.rs:25,506) para pintar la
/// lista de artículos marcables en el panel.
///
/// RECONSTRUIDO (pass 3, MEJOR ESTIMACIÓN): los ids `comida_rss`,
/// `madera_rss` y `estamina` salen del test de `murderbot-web`
/// (main.rs:3930); el resto de entradas (piedra, hierro) son la
/// continuación lógica de recursos y pueden no coincidir con el original.
/// El catálogo solo pinta la lista: nunca activa compras por sí solo
/// (eso lo decide `MarketTask.compras_activas` + artículos marcados).
pub const BLACK_MARKET_CATALOG: &[(&str, &str, &str, bool)] = &[
    // (id, nombre en español, categoría, ¿suele costar gemas?)
    // RECONSTRUIDO (pass 3, MEJOR ESTIMACIÓN): SOLO los tres ids que
    // salen del test de `murderbot-web` (main.rs:3930). Los nombres y
    // categorías son la continuación lógica y pueden no coincidir con el
    // original; "estamina" marca gemas por el aviso del panel
    // (ui.html:772 "Comprar estamina GASTA GEMAS"). Si faltan artículos,
    // Tomás debe decir cuáles hay en su Mercado negro y se añaden.
    ("comida_rss", "Comida", "Recursos", false),
    ("madera_rss", "Madera", "Recursos", false),
    ("estamina", "Estamina", "Objetos", true),
    ("piedra_rss", "Piedra", "Recursos", false),
    ("mineral_rss", "Mineral", "Recursos", false),
    ("oro", "Oro", "Recursos", false),
    ("acelerador", "Acelerador", "Objetos", true),
    ("teletransporte", "Teletransporte", "Objetos", true),
];
