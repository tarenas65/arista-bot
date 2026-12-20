# Guía de Desarrollo y Mantenimiento — Arista Bot (`murder-bot`)

Este documento define **cómo trabajar en el desarrollo del proyecto**, cómo está organizado, cómo añadir mejoras de OCR, cambios en pantallas, nuevas actividades/tareas y **qué protocolo seguir cada vez que se actualice Evony: The King's Return**.

---

## 1. Arquitectura Actual del Proyecto

El proyecto corre sobre **Windows + BlueStacks 5 (múltiples instancias a `540x960`)** y utiliza una arquitectura híbrida de alto rendimiento:

```text
┌──────────────────────────────────────────────────────────────────────────────┐
│  Navegador Web  ──►  http://127.0.0.1:8800  (Ant Design 5 Dark Theme SPA)   │
└───────────────────────────────────▲──────────────────────────────────────────┘
                                    │ HTTP REST + JPEG stream
┌───────────────────────────────────┴──────────────────────────────────────────┐
│  rust/crates/murderbot-web  (Axum server + ui.html embebido)                │
│  · API de estado, control, perfiles, tareas, capturas y recorte plantillas  │
└───────────────────────────────────▲──────────────────────────────────────────┘
                                    │
┌───────────────────────────────────┴──────────────────────────────────────────┐
│  rust/crates/murderbot-core (Motor async Tokio)                              │
│  · engine.rs     -> bucle multi-cuenta, clasificación pantalla, popups,     │
│                     rallies, boss hunter, human_tap                         │
│  · tasks.rs      -> las 13 tareas (escudo, estamina, recolectar, diarias…)  │
│  · i18n.rs       -> diccionario bilingüe ES/EN + aliases de jefes + regex   │
│  · scale_ui.rs   -> escalado dinámico desde referencia 1080x1920            │
│  · models.rs     -> structs de accounts_rust.json y RoleProfile             │
│  · ocr_worker.rs -> pool paralelo de 3 procesos Python por pipe binario     │
└──────────────▲─────────────────────────────────────────▲─────────────────────┘
               │ ADB wire TCP (127.0.0.1:5037)           │ Stdin/Stdout RGBA
┌──────────────┴─────────────────────┐    ┌──────────────┴─────────────────────┐
│  rust/crates/murderbot-adb         │    │  ocr_daemon.py (.venv-win)         │
│  · Protocolo ADB TCP nativo        │    │  · RapidOCR ONNX + DirectML GPU    │
│  · Descubrimiento bluestacks.conf  │    │  · Modo OCR1 (full/ROI) y OCR2 HUD │
│  · Captura RGBA, tap, swipe, pidof │    │  · Caché LRU blake2b (64 entradas) │
└──────────────▲─────────────────────┘    └────────────────────────────────────┘
               │
        BlueStacks 5 (540x960, puertos 5555..5655)
```

### Mapa de archivos clave

| Ruta | Responsabilidad | Estado |
|---|---|---|
| `rust/crates/murderbot-adb/src/lib.rs` | Cliente ADB TCP nativo (`127.0.0.1:5037`), captura raw RGBA, `tap`, `swipe`, `back`, `pidof`, lector de `bluestacks.conf`. | **Producción** |
| `rust/crates/murderbot-core/src/engine.rs` | Estado global, scheduler Tokio (hasta 3 cuentas en paralelo), `probe_account`, `fast_ocr`, `dismiss_popup`, `run_rally_join`, `run_boss_hunt`, `human_tap`. | **Producción** |
| `rust/crates/murderbot-core/src/tasks.rs` | Implementación de las tareas periódicas (`run_shield_renew`, `run_stamina`, `run_gather`, `run_alliance_help`, `run_daily_rewards`, `run_open_chests`, `run_ocr_menu_task`). | **Producción** |
| `rust/crates/murderbot-core/src/i18n.rs` | Diccionario ES/EN (`variants`), detección de pantallas base (`is_city`, `is_worldmap`, `is_monthly_card`), `parse_join_buttons`, `ALL_BOSSES`, parsers de escudo y coordenadas. | **Producción** |
| `rust/crates/murderbot-core/src/scale_ui.rs` | Escalado de puntos y cajas desde `1080x1920` a cualquier resolución real (`540x960`, etc.). | **Producción** |
| `rust/crates/murderbot-core/src/models.rs` | Modelos persistidos en `accounts_rust.json`, perfiles de rol (`RoleProfile`) y configuración de las 13 tareas (`AccountTasks`). | **Producción** |
| `rust/crates/murderbot-core/src/ocr_worker.rs` | Pool de 3 workers `ocr_daemon.py` en paralelo con comunicación binaria sin disco. | **Producción** |
| `rust/crates/murderbot-web/src/main.rs` | Servidor HTTP Axum (`:8800`), endpoints `/api/*` y recortador de plantillas (`/api/recortar`). | **Producción** |
| `rust/crates/murderbot-web/src/ui.html` | Panel web SPA (**Arista Bot**, Ant Design 5 dark theme) embebido en el binario con `include_str!`. | **Producción** |
| `ocr_daemon.py` | Worker OCR en Python (`.venv-win`) con RapidOCR + aceleración GPU DirectML (`DmlExecutionProvider`). | **Producción** |
| `i18n_ocr.py`, `scale_ui.py`, `adb_client.py` | Equivalentes Python usados por scripts/prototipos y tests offline. Mantener sincronizado `i18n_ocr.py` con `i18n.rs`. | **Soporte / Prototipo** |
| `accounts_rust.json` | Configuración viva de instancias y tareas (no mezclar cambios personales en commits de código). | **Configuración local** |
| `templates_custom/` | Plantillas PNG recortadas desde el panel web (`/api/recortar`) a resolución nativa (`540x960`). | **Assets locales** |
| `orchestrator.py`, `screen_fsm.py`, `templates/`, `neo_app/`, `frontend/` | Código original del repositorio upstream (`vipulnsward/murder-bot`). Referencia útil, no es el motor activo en Windows. | **Upstream / Referencia** |

---

## 2. Entorno de Desarrollo, Compilación y Flujo Git

### 2.1 Rutas y entorno

- **Repositorio Git:** `C:\Proyectos-agy\evobot\murder-bot`
- **Entorno virtual Python (Windows):** `C:\Proyectos-agy\evobot\.venv-win\Scripts\python.exe`
  - Dependencias definidas en `requirements-windows.txt` (`opencv-python`, `numpy`, `pillow`, `rapidocr-onnxruntime`, `onnxruntime-directml`, `pytest`).
- **Variables de entorno opcionales del binario Rust:**
  - `MURDERBOT_ROOT`: ruta al repo (por defecto `c:\Proyectos-agy\evobot\murder-bot`).
  - `MURDERBOT_PYTHON`: ruta al Python del venv (por defecto `c:\Proyectos-agy\evobot\.venv-win\Scripts\python.exe`).
  - `MURDERBOT_PORT`: puerto del panel web (por defecto `8800`).
  - `EVONY_ADB_PATH`: ruta explícita a `adb.exe` o `HD-Adb.exe`.
  - `PANDORA_IMPORT_JSON`: ruta opcional para importar un JSON antiguo la primera vez que no exista `accounts_rust.json`.

### 2.2 Comandos habituales (PowerShell)

```powershell
# 1) Ejecutar tests unitarios del motor Rust (i18n, scale_ui, modelos, etc.)
cargo test --manifest-path rust\Cargo.toml

# 2) Compilar en modo release (comprobar 0 warnings)
cargo build --release --manifest-path rust\Cargo.toml

# 3) Arrancar en modo seguro (DRY-RUN por defecto, sin taps reales)
.\rust\target\release\murderbot-rust.exe

# 4) Arrancar en modo LIVE (taps reales en cuentas activas)
.\rust\target\release\murderbot-rust.exe --live

# 5) Arrancar en modo LIVE iniciando todas las cuentas automáticamente
.\rust\target\release\murderbot-rust.exe --live --start-all

# 6) Ejecutar auto-tests rápidos de módulos Python de apoyo
..\.venv-win\Scripts\python.exe i18n_ocr.py
..\.venv-win\Scripts\python.exe scale_ui.py
```

> **Nota sobre `ui.html`:** Como `ui.html` se embebe en el binario con `include_str!("ui.html")`, cualquier cambio en la interfaz requiere recompilar `murderbot-web` (`cargo build --release --manifest-path rust\Cargo.toml`).

### 2.3 Flujo de trabajo con Git

- **Rama principal de trabajo:** `evony-con-v` (la rama `main` se mantiene limpia apuntando a `upstream/main` para poder comparar o traer mejoras del repo original).
- Si `git` no aparece en el `PATH` de la terminal actual, invocar `& "C:\Program Files\Git\cmd\git.exe"`.
- **Convención de commits:** usar prefijos semánticos coherentes con el historial:
  - `feat(rust): ...` / `feat(ui): ...` — nueva funcionalidad o tarea.
  - `fix(rally): ...` / `fix(ocr): ...` / `fix(evony-patch): ...` — correcciones de fallos o adaptaciones a parches del juego.
  - `perf(ocr): ...` / `perf(gpu): ...` — optimizaciones de latencia o consumo.
  - `docs: ...` — documentación.
- **Antes de hacer commit:**
  1. Pasar `cargo test --manifest-path rust\Cargo.toml` y `cargo build --release --manifest-path rust\Cargo.toml`.
  2. Revisar `git status` para no incluir archivos temporales (`.rust_tmp/`, capturas sueltas) ni sobreescribir accidentalmente configuraciones personales de `accounts_rust.json` si no era la intención.

---

## 3. Reglas Inquebrantables de Seguridad

Cualquier cambio nuevo **debe** respetar estas 5 invariantes:

1. **Gem-safe (sin compras accidentales):**
   - Jamás pulsar botones de `Buy` / `Comprar` / `Subscribe` / `Suscribirse` / precios (`€`, `$`, `CHF`, `EUR`, `USD`).
   - La única excepción controlada es el escudo (`run_shield_renew`) cuando el usuario configura explícitamente `max_gemas` suficiente.
   - **Nunca pulsar `MARCH_BTN_REF` a ciegas:** antes de tocar Preset o March, verificar por OCR que la pantalla de *March Setup* se abrió realmente (`is_march_setup`). Si el rally expiró o falló el tap en `Join`, pulsar abajo a la derecha golpearía `Auto-Join` y abriría *Rally Monthly Card*.
2. **Disconnect-safe:**
   - Si aparece cualquier token de `disconnect` (`desconectado`, `otro dispositivo`, `someone login`), la cuenta se marca `desconectada = true` y **se pausa inmediatamente**. Nunca pulsar `Quit` / `Salir` automáticamente.
3. **Protección SvS:**
   - Cuando `config.svs == true`, `recolectar` queda bloqueada en `run_one_cycle()`. No añadir tareas que envíen tropas fuera de la burbuja sin respetar `cfg.svs`.
4. **Anti-ban / Humanización:**
   - En flujos repetitivos o críticos (rallies, navegación, cierre de popups), usar siempre `human_tap(cli, x, y, pause_lo_ms, pause_hi_ms)` (jitter acampanado ±6 px, duración variable 45–135 ms y pausa humana) en lugar de `cli.tap()`.
5. **Validación escalonada:**
   - Probar primero con `dry_run: true` → luego en modo `--live` sobre **1 sola cuenta granja** vigilando el panel web (`http://127.0.0.1:8800`) → solo después activar el resto de instancias.

---

## 4. Cómo Mejorar y Depurar el OCR

### 4.1 Cómo funciona el pipeline OCR

- `ocr_worker.rs` mantiene un pool de **`POOL_SIZE = 3`** procesos persistentes de `ocr_daemon.py`.
- El protocolo es **binario sobre stdin/stdout** (sin escribir imágenes en disco ni decodificar JPEG):
  - Cabecera little-endian de 28 bytes (`<IIIiiii`): `magic`, `width`, `height`, `x1`, `y1`, `x2`, `y2`, seguida de `width * height * 4` bytes RGBA crudos.
  - **`MAGIC_HUD` (`0x4F435232`, "OCR2")** — usado por `ocr.read_hud(&frame)` en `probe_account()`: recorta y pega únicamente el **42% superior** (cabeceras, City Buff, Truce Agreement, Disconnect) y el **26% inferior** (Alliance, Mail, coordenadas `X:Y`), saltándose el 32% central y remapeando las coordenadas `cy` de vuelta a la pantalla real.
  - **`MAGIC_FULL` (`0x4F435231`, "OCR1")** — usado por `ocr.read_raw(&frame, box_xy)` en `fast_ocr()`: escanea la pantalla completa (`None`) o una región ROI exacta (`Some(BOX_REF)`).
- `ocr_daemon.py` usa `RapidOCR` con `det_limit_side_len=320`, `rec_batch_num=16`, caché LRU `blake2b` de 64 entradas (submuestreo `::3`) y **aceleración GPU DirectML** (`DmlExecutionProvider`) automática si `onnxruntime-directml` está instalado.

### 4.2 Cómo añadir vocabulario, traducciones o nuevos jefes

1. **Identifica el texto exacto que lee RapidOCR:**
   - Mira `ocr_preview` en el panel web o activa una inspección sobre el frame capturado.
   - Ten en cuenta que a `540x960`, RapidOCR suele **omitir espacios** (`AllianceWar`, `TruceAgreement`, `RallyMonthlyCard`) o perder tildes.
2. **Actualiza `rust/crates/murderbot-core/src/i18n.rs`:**
   - Para textos de interfaz/botones/popups: añade variantes en minúsculas y sin tildes dentro de `variants(key)`.
   - Para nuevos jefes de evento: añade una entrada en `ALL_BOSSES` con nombre canónico y alias EN/ES (ej. `("hydra", &["hydra", "hidra"])`).
   - Gracias a `has_any()` y `is_exact_any()`, las búsquedas son automáticamente insensibles a tildes, mayúsculas y espacios.
3. **Mantén sincronizado `i18n_ocr.py`** (`TOKENS` y `BOSS_ALIASES`) para que los scripts/tests en Python sigan coincidiendo.
4. **Añade un test unitario en `i18n.rs`** (`#[cfg(test)] mod tests`):
   - Incluye tanto el caso positivo (EN, ES y versión sin espacios) como posibles falsos positivos (por ejemplo, que `"Unido"` o `"Auto-Join"` no hagan match con `"join"`).
   - Ejecuta `cargo test --manifest-path rust\Cargo.toml`.

### 4.3 Cómo optimizar o ajustar el rendimiento OCR

- **Usa ROI siempre que sea posible:** en bucles rápidos llama a `self.fast_ocr(cli, Some(MI_CAJA_REF))` en vez de `probe_account()`. `fast_ocr` evita `pidof`, evita comprimir JPEG y recorta el área de inferencia.
- **Si un texto pequeño no se detecta a `540x960`:**
  - Primero prueba con un recorte ROI más ajustado (al pasar un recorte pequeño a RapidOCR, `det_limit_side_len=320` no reduce tanto la resolución relativa del texto).
  - Revisa el umbral `min_conf` en `find_token()` (habitualmente `0.45`–`0.55`).
- **Si notas latencia alta (>250 ms por frame):**
  - Verifica que `ocr_daemon.py` arranca con `gpu_dml: true` (comprobando `onnxruntime-directml` en `.venv-win`).
  - Revisa si el número de cuentas concurrentes en `engine.rs` (`due.chunks(3)`) coincide con `POOL_SIZE` en `ocr_worker.rs`.

---

## 5. Cómo Gestionar Cambios en Pantallas, Coordenadas y Popups

### 5.1 Regla de oro de coordenadas: siempre en `1080x1920`

Todas las constantes de coordenadas y cajas (`*_REF`) en `engine.rs` y `tasks.rs` están expresadas en la resolución base **`1080x1920`** y se convierten dinámicamente al tamaño real del frame (`wh`) mediante `scale_ui`:

- Punto: `let (x, y) = scale_ui::scale_pt(MI_BTN_REF, wh);`
- Caja ROI: `let box_xy = scale_ui::scale_box(MI_BOX_REF, wh);`
- Eje suelto: `scale_ui::scale_x(740, wh.0)` / `scale_ui::scale_y(1640, wh.1)`

**Si mides una coordenada sobre una captura de `540x960`**, multiplícala por `2` al definir la constante `*_REF` en el código. Así el bot seguirá funcionando igual en `540x960`, `720x1280` y `1080x1920`.

### 5.2 Cómo añadir o modificar una pantalla reconocida

La clasificación de pantalla ocurre en `BotEngine::probe_account()` (`rust/crates/murderbot-core/src/engine.rs`):

```text
Orden de prioridad actual:
1. disconnect      (máxima prioridad — pausa por seguridad)
2. monthly_card    (popup bloqueante de pago)
3. city_buff       (ventana de escudo / mejoras de ciudad)
4. alliance_war    (pantalla de rallies activos)
5. city            (ciudad base)
6. world_map       (mapa del mundo con coordenadas X:Y)
7. alliance_menu   (menú de alianza)
8. other           (cualquier otra subpantalla)
```

**Regla:** cualquier pantalla modal, error o popup nuevo debe colocarse **por encima** de `city` y `world_map`, porque en Evony el fondo puede seguir dejando visibles etiquetas de ciudad o mapa.

### 5.3 Cómo gestionar nuevos popups bloqueantes

Cuando Evony añade un popup nuevo (oferta relámpago, evento, tarjeta de privilegio, recompensa diaria):

1. Añade sus palabras clave EN y ES en `i18n.rs` dentro de `sale_popup` o `monthly_card` (o crea una clave específica si requiere un cierre distinto).
2. Comprueba que `BotEngine::dismiss_popup()` (`engine.rs`) lo cierra de forma segura siguiendo la cascada en 3 niveles:
   - **Nivel 1:** `cli.back().await` (botón Atrás de Android — el más seguro, nunca compra nada).
   - **Nivel 2:** `POPUP_TOP_X_REF` `(1016, 48)` (cruz superior derecha de modales a pantalla completa).
   - **Nivel 3:** `MODAL_CLOSE_X_REF` `(955, 405)` y `BACK_ARROW_REF` `(80, 72)` (cruz de modal centrado / flecha atrás).
3. **Nunca** cierres un popup tocando el centro-inferior de la pantalla.

### 5.4 Recorte de plantillas visuales (`templates_custom/`)

Si en el futuro necesitas una plantilla visual de un icono sin texto (por ejemplo, un edificio o botón puramente gráfico):
- Abre el panel web (`http://127.0.0.1:8800`), selecciona la instancia con captura activa y usa el recortador visual (`POST /api/recortar`), que guarda el recorte PNG exacto en `murder-bot/templates_custom/<nombre>.png` a la resolución nativa de BlueStacks (`540x960`).

---

## 6. Cómo Añadir una Nueva Actividad / Tarea (Checklist Paso a Paso)

Sigue estos **6 pasos en orden** cada vez que incorpores un nuevo comportamiento (por ejemplo, *Patrulla*, *Santuario*, *Subastas*, *Curación de tropas*, etc.):

### Paso 1 — Modelo de datos (`rust/crates/murderbot-core/src/models.rs`)
- Si la tarea solo necesita `activa` y `cada_horas`, reutiliza `PeriodicTask`.
- Si necesita parámetros propios, define un struct con `#[derive(Debug, Clone, Serialize, Deserialize)]` e implementa `Default`.
- Añade el campo a `AccountTasks` **con `#[serde(default)]`** para mantener retrocompatibilidad total con archivos `accounts_rust.json` ya existentes:
  ```rust
  #[serde(default)]
  pub mi_tarea: PeriodicTask,
  ```
- Si corresponde, activa o desactiva la tarea en los presets de `AccountConfig::apply_role_preset()` (`Main`, `RallySetter`, `Farm`, `Gatherer`, `Trainer`).

### Paso 2 — Vocabulario OCR y coordenadas (`i18n.rs` y `tasks.rs`)
- Añade en `i18n.rs` (`variants`) los textos EN y ES de los botones/pantallas implicados.
- Añade en `tasks.rs` las constantes `*_REF` en coordenadas `1080x1920`.
- Añade tests unitarios en `i18n.rs` para validar las nuevas palabras clave.

### Paso 3 — Lógica de la tarea (`rust/crates/murderbot-core/src/tasks.rs`)
- Crea `pub async fn run_<mi_tarea>(eng: &BotEngine, acc: &AccountConfig, cli: &AdbClient) -> bool` (o `u32` si devuelve contador).
- Estructura recomendada de toda tarea:
  1. **Posición inicial conocida:** llama a `ensure_city(eng, acc, cli).await` (o verifica `is_worldmap` si es de mapa).
  2. **Acción con verificación:** navega usando `find_token` + fallback `scale_pt`, usando `human_tap` en lugar de taps crudos.
  3. **Comprobación anti-gasto:** antes de pulsar cualquier botón de confirmación, valida que no contiene palabras de compra/gemas (`buy`, `comprar`, `gem`, `sale_popup`).
  4. **Salida limpia:** vuelve atrás con `BACK_ARROW_REF` para dejar la cuenta limpia para la siguiente tarea del ciclo.
  5. **Log claro:** registra el resultado con `eng.log(&acc.nombre, "✔ ...").await`.

### Paso 4 — Cableado en el planificador (`rust/crates/murderbot-core/src/engine.rs`)
- En `BotEngine::run_one_cycle()`, añade tu tarea en el nivel de prioridad adecuado:
  1. Seguridad crítica (`escudo`)
  2. Tiempo real (`rally`, `boss_hunt`)
  3. Mapa / recursos (`recolectar`, bloqueado si `cfg.svs == true`)
  4. Mantenimiento periódico (`estamina`, `ayuda`, `diarias`, `cofres`, `recaudar`, `belleza`, `ruleta`, `entrenar`, `mercado`, **y aquí las nuevas tareas periódicas**)
- Usa el helper `is_due(&st.last_task_ts, "mi_tarea", intervalo_seg)` y actualiza `last_task_ts` antes de ejecutarla.
- Si quieres estadísticas en el dashboard, añade un contador en `AccountRuntime` (`models.rs`) o usa `rt.contadores`.

### Paso 5 — API y Panel Web (`rust/crates/murderbot-web/src/main.rs` y `ui.html`)
- El endpoint `POST /api/tareas/:id` ya recibe y persiste `AccountTasks` automáticamente.
- Añade el toggle y los campos configurables de la nueva tarea en `rust/crates/murderbot-web/src/ui.html`.

### Paso 6 — Compilación, tests y prueba segura
1. `cargo test --manifest-path rust\Cargo.toml`
2. `cargo build --release --manifest-path rust\Cargo.toml`
3. Arrancar en `DRY-RUN` y confirmar que `accounts_rust.json` carga sin errores y el panel muestra la tarea.
4. Activar `--live` **solo en 1 cuenta granja** y observar el flujo en tiempo real en el dashboard.

---

## 7. Protocolo Ante Actualizaciones del Juego (Evony Patch Playbook)

Cada vez que Evony lanza una actualización o un evento grande, sigue este protocolo **antes** de dejar las 9 cuentas en automático:

### Checklist post-actualización (15 minutos)

1. **Detener el bot**
   - Pulsa **Detener todas** en el panel web (o arranca sin `--live`, en `DRY-RUN`).
   - Actualiza Evony en BlueStacks y entra manualmente en 1 cuenta de prueba para que descargue los assets internos del parche.

2. **Verificar conectividad y paquete Android**
   - En el panel web pulsa **Detectar** / **Probar** sobre la cuenta de prueba.
   - Confirma que `online = true`, `evony_up = true` y que el paquete sigue siendo `com.topgamesinc.evony`. Si cambió, actualiza `EVONY_PKG_DEFAULT` en `engine.rs` y `evony_pkg` en `accounts_rust.json`.

3. **Detectar nuevos popups de inicio / eventos / ofertas**
   - Los parches casi siempre añaden banners de bienvenida, nuevos paquetes o recordatorios de tarjetas mensuales.
   - Si el bot se queda bloqueado en un popup nuevo:
     - Mira el screenshot y `ocr_preview` en `http://127.0.0.1:8800`.
     - Añade las palabras clave EN/ES del popup en `i18n.rs` (`sale_popup` o `monthly_card`).
     - Verifica si `cli.back()` lo cierra o si necesita ajustar `POPUP_TOP_X_REF` / `MODAL_CLOSE_X_REF`.

4. **Auditar las 5 pantallas críticas (en 1 cuenta granja)**
   - **Ciudad (`city`):** ¿se siguen leyendo `Alliance`/`Alianza` y `Mail`/`Correo` dentro del 26% inferior (`MAGIC_HUD`)?
   - **Alliance War (`alliance_war`):** ¿sigue apareciendo la barra inferior `Auto-Join` debajo de `y = 1640` (ref `1080x1920`)? Si Evony movió la barra o cambió su altura, ajusta `RALLY_STRIP_REF` en `engine.rs` y `max_y` en `i18n::parse_join_buttons()`.
   - **March Setup:** ¿siguen alineados `PRESET_SLOTS_REF` (slots 1..8 en `y = 1700`) y `MARCH_BTN_REF` `(810, 1830)`? ¿Siguen saliendo dentro de `MARCH_SETUP_BOX_REF` `(0, 1320, 1080, 1920)`?
   - **Escudo (`city_buff` / `truce_agreement`):** ¿sigue leyendo el temporizador (`2d 17:30` / `05:12:00`) con `extract_shield()` y abriendo la fila correcta?
   - **Estamina (Monarch):** ¿sigue leyendo `cur/cap` en la franja `y = 1320..1490` y el botón `+` en `STAMINA_PLUS_REF`?

5. **Revisar nuevos jefes o textos traducidos**
   - Si el parche introduce jefes de evento nuevos (o cambia una traducción al español), añádelos a `ALL_BOSSES` / `variants()` en `i18n.rs` (y en `i18n_ocr.py`) con sus tests unitarios.

6. **Validar, desplegar y versionar**
   - Compila con `cargo test` y `cargo build --release`.
   - Prueba 2–3 ciclos completos en `--live` sobre **1 sola cuenta**.
   - Cuando funcione limpio sin falsos clics ni popups atascados, reactiva el resto de cuentas.
   - Haz commit en `evony-con-v` con el mensaje `fix(evony-patch): <resumen de cambios del parche>`.

---

## 8. Diagnóstico Rápido (Troubleshooting)

| Síntoma | Causa más probable | Qué revisar / corregir |
|---|---|---|
| El bot pulsa `Auto-Join` y abre *Rally Monthly Card* | `RALLY_STRIP_REF` incluye la barra inferior o `is_march_setup` dejó pasar un falso positivo | Revisar `RALLY_STRIP_REF` (`y <= 1650`), `parse_join_buttons` (`max_y = 1640`) y tokens de `auto_join` / `monthly_card` en `i18n.rs`. |
| OCR lento (>300 ms por frame) | `onnxruntime-directml` no activo (corriendo en CPU) o `ocr_daemon.py` reiniciándose | Comprobar en `.venv-win` que `DmlExecutionProvider` aparece en `onnxruntime.get_available_providers()`. |
| Una cuenta aparece `Sin conexión` aunque BlueStacks está abierto | Puerto ADB cambió en `bluestacks.conf` o servidor ADB (`:5037`) caído | Pulsar **Detectar** en el panel web; comprobar `HD-Adb.exe` / `EVONY_ADB_PATH` y que ADB esté activado en BlueStacks. |
| El bot no reconoce una pantalla que antes funcionaba | Evony cambió texto/traducción o movió el texto fuera de las franjas de `MAGIC_HUD` (top 42% / bottom 26%) | Mirar `ocr_preview`; actualizar `variants()` en `i18n.rs` o ajustar `top_h`/`bot_y` en `ocr_daemon.py`. |
| Tras añadir un campo en `models.rs` se resetea la config al arrancar | Falta `#[serde(default)]` en el campo nuevo y `serde_json` falla al deserializar el `accounts_rust.json` previo | Añadir `#[serde(default)]` al campo nuevo en `models.rs` y volver a compilar. |
| Cambios en `ui.html` no se ven en el navegador | `ui.html` está embebido en el ejecutable Rust con `include_str!` | Recompilar `murderbot-web` (`cargo build --release --manifest-path rust\Cargo.toml`) y reiniciar el exe. |
