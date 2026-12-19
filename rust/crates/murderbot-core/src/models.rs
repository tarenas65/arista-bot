//! Persistent data models: Role Profiles, 13 Pandora Games tasks + Boss Hunter, Global Settings.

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
}

impl Default for GlobalConfig {
    fn default() -> Self {
        Self {
            intervalo_segundos: 30,
            svs: true,
            idioma_juego: "auto".into(),
            dry_run: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RallyTask {
    pub activa: bool,
    pub preset: u8,
    pub por_vuelta: u8,
    pub reserva_marchas: u8,
    pub tropa_t1: String, // "Caballo 1" | "Arquero 1" | "Terrestre 1"
    pub rallies: Vec<String>,
    pub solo_jefes: bool,
    pub max_segundos: u32,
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
        }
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
    pub jefes: Vec<String>,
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
            jefes: vec![
                "ymir".into(),
                "cerberus".into(),
                "hydra".into(),
                "bayard".into(),
                "pan".into(),
                "viking".into(),
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatherTask {
    pub activa: bool,
    pub recursos: Vec<String>,
    pub nivel_min: u8,
    pub nivel_max: u8,
    pub por_vuelta: u8,
    pub preset: u8,
}

impl Default for GatherTask {
    fn default() -> Self {
        Self {
            activa: false,
            recursos: vec!["Comida".into(), "Madera".into(), "Piedra".into(), "Hierro".into()],
            nivel_min: 1,
            nivel_max: 14,
            por_vuelta: 2,
            preset: 3,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShieldTask {
    pub activa: bool,
    pub tipo: String, // "8h" | "24h" | "3d" | "7d"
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
}

impl Default for MarketTask {
    fn default() -> Self {
        Self {
            activa: false,
            max_gemas_dia: 2000,
            cada_horas: 2.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeriodicTask {
    pub activa: bool,
    pub cada_horas: f64,
    #[serde(default)]
    pub regalos: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountTasks {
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
}

impl Default for AccountTasks {
    fn default() -> Self {
        Self {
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
}

impl AccountConfig {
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
    pub recolec_hoy: u32,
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
}
