# Arista Bot — Automatización Multicuenta para Evony: The King's Return

**Arista Bot** es una plataforma local de automatización multicuenta para **Evony: The King's Return** en **Windows + BlueStacks 5**, construida con un motor nativo en **Rust (Tokio + ADB TCP)**, un pool paralelo de **RapidOCR acelerado por GPU DirectML** y un **panel web oscuro (Ant Design 5)** servido localmente en `http://127.0.0.1:8800`.

> **Seguridad por diseño:** Gem-safe (nunca pulsa Comprar ni gasta gemas sin límite explícito en escudo), *disconnect-safe* (pausa la cuenta automáticamente ante desconexión y jamás pulsa *Quit/Salir*), protección **SvS** (bloquea recolección fuera de burbuja) y toques humanizados anti-ban.  
> *Aviso: automatizar Evony puede incumplir sus Términos de Servicio. Úsalo bajo tu propia responsabilidad.*

---

## Capturas de pantalla

### Panel principal — Overview y configuración general
![Arista Bot Overview](docs/screenshots/overview.png)

### Gestión de Rallies — Auto-Join multicuenta y plantillas para Granjas
![Arista Bot Gestión de Rallies](docs/screenshots/rallies.png)

### Escudos (Auto-Shield), Recolección, Estamina, Diarias y Entrenamiento T1
![Arista Bot Escudos, Granja y T1](docs/screenshots/defense.png)

---

## Características principales

- **Motor nativo en Rust (`murderbot-adb` + `murderbot-core` + `murderbot-web`):**
  - Cliente **ADB TCP nativo** (`127.0.0.1:5037`) sin lanzar subprocesos `adb.exe` por cada captura o toque.
  - Descubrimiento automático de instancias de **BlueStacks 5** desde `bluestacks.conf`.
  - Ejecución concurrente multi-instancia con **Tokio** (escalado nativo desde `1080x1920` a **`540x960`**).
- **OCR ultrarrápido con GPU (`ocr_daemon.py` + `ocr_worker.rs`):**
  - Pool paralelo de **3 procesos RapidOCR** sobre pipe binario RGBA (*zero-disk*, sin codificar JPEG).
  - Aceleración **DirectML GPU** (`onnxruntime-directml`, ~72 ms por inferencia) + caché LRU `blake2b`.
  - Modo **HUD Strip (`OCR2`)** que analiza solo la cabecera y barra inferior para estado/escudo/pantalla, y recortes **ROI (`OCR1`)** para bucles críticos.
  - Diccionario **bilingüe ES / EN** tolerante a tildes y palabras pegadas (`AllianceWar`, `TruceAgreement`, `RallyMonthlyCard`).
- **13 tareas automatizadas y Perfiles de Rol en 1 clic (`Main`, `RallySetter`, `Farm`, `Gatherer`, `Trainer`, `Custom`):**
  - **Auto-Join Rallies:** entra en *Alliance War → Monster War*, ignora la barra inferior *Auto-Join*, verifica *March Setup* por OCR antes de tocar Preset (I–VIII) / March y descarta de forma segura popups de *Rally Monthly Card* u ofertas.
  - **Caza de Jefes & Rally Setter:** busca jefes configurables (Ymir, Cerberus, Hydra, Bayard, Pan, Viking, etc.) respetando radio de alianza (*hive*) y reserva de estamina.
  - **Auto-Shield (Truce Agreement):** monitoriza el temporizador de burbuja y renueva antes del umbral configurado.
  - **Auto-Stamina:** recarga estamina usando exclusivamente objetos propios del inventario.
  - **Recolección de recursos:** bloqueada automáticamente cuando **Modo SvS** está activo.
  - **Mantenimiento periódico:** Ayuda de Alianza (*Help All*), Recompensas Diarias, Cofres de inventario, Recaudación de Oro, Belleza, Ruleta, Entrenamiento T1 y Mercado Negro.
- **Panel de control web (`http://127.0.0.1:8800`):**
  - 7 páginas: *Overview*, *Imperio*, *Gestión de Rallies*, *Caza de Jefes & Setter*, *Escudos/Granja/T1*, *Recortador Visual de Plantillas (540×960)* y *Logs en Tiempo Real*.
  - Toggle instantáneo entre **DRY-RUN** (simulación segura sin toques) y **LIVE**, y control global de **SvS ON/OFF**.

---

## Arquitectura

```text
Navegador (http://127.0.0.1:8800)
        │  REST + JPEG stream
        ▼
murderbot-web (Axum + ui.html Ant Design 5)
        │
        ▼
murderbot-core (Tokio · engine · tasks · i18n · scale_ui · models)
   ├──► murderbot-adb (ADB TCP nativo :5037) ──► BlueStacks 5 (540×960)
   └──► ocr_worker (3× pipe RGBA sin disco)  ──► ocr_daemon.py (RapidOCR + DirectML GPU)
```

---

## Inicio rápido (Windows + BlueStacks 5)

### Requisitos
- **Windows 10/11** con **BlueStacks 5** (acceso ADB habilitado en ajustes de BlueStacks, instancias recomendadas a `540x960`).
- **Rust** (`cargo` / `rustc`) y **Python 3.12+**.

### 1. Instalar dependencias Python para el worker OCR
```powershell
python -m venv ..\.venv-win
..\.venv-win\Scripts\pip.exe install -r requirements-windows.txt
```

### 2. Compilar y ejecutar tests del motor Rust
```powershell
cargo test --manifest-path rust\Cargo.toml
cargo build --release --manifest-path rust\Cargo.toml
```

### 3. Arrancar el panel de control
```powershell
# Modo seguro (DRY-RUN por defecto — solo lectura, sin toques)
.\rust\target\release\murderbot-rust.exe

# Modo LIVE (taps reales en las cuentas iniciadas)
.\rust\target\release\murderbot-rust.exe --live

# Modo LIVE iniciando automáticamente todas las cuentas configuradas
.\rust\target\release\murderbot-rust.exe --live --start-all
```

Abre `http://127.0.0.1:8800` en tu navegador y pulsa **Detectar instancias**.

---

## Documentación de desarrollo y mantenimiento

Para trabajar en el código, mejorar el OCR, adaptar pantallas, añadir nuevas tareas o seguir el protocolo paso a paso cuando **Evony** publique una actualización, consulta la guía completa en:

- **[DESARROLLO.md](./DESARROLLO.md)** — Arquitectura, flujo Git, invariantes de seguridad, guía de OCR, escalado de pantallas, checklist de 6 pasos para nuevas actividades y *Evony Patch Playbook*.

---

## Estructura del repositorio

| Ruta | Descripción |
|---|---|
| `rust/crates/murderbot-adb/` | Cliente ADB TCP nativo y descubrimiento de instancias BlueStacks 5 |
| `rust/crates/murderbot-core/` | Motor Tokio, planificador, 13 tareas, i18n ES/EN, escalado UI y pool OCR |
| `rust/crates/murderbot-web/` | Servidor HTTP Axum y dashboard SPA embebido (`ui.html`) |
| `ocr_daemon.py` | Worker RapidOCR binario con aceleración GPU DirectML y caché LRU |
| `i18n_ocr.py`, `scale_ui.py`, `adb_client.py` | Módulos Python de soporte y auto-tests offline |
| `docs/screenshots/` | Capturas de pantalla de la interfaz (sin cuentas conectadas) |
| `DESARROLLO.md` | Guía de desarrollo, extensión de tareas y protocolo post-parche |

---

*Basado inicialmente en `vipulnsward/murder-bot` y reescrito para Windows multicuenta sobre motor nativo Rust + DirectML OCR.*
