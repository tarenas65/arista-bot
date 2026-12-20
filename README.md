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

## Novedades y características principales

> Catálogo completo con todos los parámetros, roles y páginas del panel en **[FEATURES.md](./FEATURES.md)**.

### Qué trae de nuevo Arista Bot
- **Motor nativo en Rust (`murderbot-adb` + `murderbot-core` + `murderbot-web`):**
  - Cliente **ADB TCP nativo** (`127.0.0.1:5037`) sin lanzar subprocesos `adb.exe` por cada captura o toque.
  - Descubrimiento automático de instancias de **BlueStacks 5** desde `bluestacks.conf` con soporte nativo para **9+ cuentas concurrentes** a **`540×960`** (escalado dinámico desde `1080×1920`).
  - Binario **portable** (`murderbot-rust.exe`) con autodetección de `ocr_daemon.py` y `.venv-win`, empaquetable en ZIP mediante GitHub Actions.
- **Pipeline OCR de ultra baja latencia (`ocr_daemon.py` + `ocr_worker.rs`):**
  - Pool paralelo de **3 procesos RapidOCR** sobre pipe binario RGBA (*zero-disk*, sin JPEG).
  - Aceleración **DirectML GPU** (`onnxruntime-directml`, de **386 ms → 72 ms** por frame) + caché LRU `blake2b` (<0.3 ms en pantallas sin cambios) + caché `pidof` (30 s).
  - Modo **HUD Strip (`OCR2`)** (42% superior + 26% inferior) para estado/escudo y recortes **ROI (`OCR1`)** para bucles rápidos.
  - Diccionario **bilingüe ES / EN** tolerante a tildes y palabras pegadas (`AllianceWar`, `TruceAgreement`, `RallyMonthlyCard`) + **17+ jefes** con alias en ambos idiomas.
- **Seguridad avanzada y anti-ban:**
  - **Toques humanizados (`human_tap`):** jitter acampanado (±6 px), duración de presión variable (45–135 ms) y pausas aleatorias.
  - **Protección Anti-*Auto-Join* y *Rally Monthly Card*:** ignora la barra inferior *Auto-Join*, verifica por OCR la pantalla *March Setup* antes de pulsar Preset/March y cierra popups de ofertas/tarjetas en cascada segura (*Back → X superior → X modal*).
  - **Gem-safe**, **Disconnect-safe**, **Protección SvS** (bloquea recolección fuera de ciudad) y **DRY-RUN por defecto**.
- **6 Perfiles de Rol en 1 clic y 13 tareas automatizadas:**
  - Roles: **Principal (`Main`)**, **Setter Jefes (`RallySetter`)**, **Granja Rally (`Farm`)**, **Recolector (`Gatherer`)**, **Entrenador T1 (`Trainer`)** y **Personalizado (`Custom`)**.
  - Tareas: **Auto-Join Rallies** (con plantilla masiva para todas las Granjas), **Caza de Jefes & Rally Setter** (modos *Crear Rally* y *Solo* con radio de alianza *hive* y reserva de estamina), **Auto-Shield**, **Auto-Stamina**, **Recolección**, **Ayuda de Alianza**, **Diarias**, **Cofres**, **Recaudación de Oro**, **Belleza**, **Ruleta**, **Entrenamiento T1** y **Mercado Negro**.
- **Panel de control web moderno (`http://127.0.0.1:8800`):**
  - Tema oscuro **Ant Design 5** con **7 páginas** (*Overview*, *Imperio*, *Gestión de Rallies*, *Caza de Jefes & Setter*, *Escudos/Granja/T1*, *Recortador Visual de Plantillas 540×960* y *Logs en Tiempo Real*).
  - Desplegables de Presets `I`–`VIII`, interruptores switch, píldoras rápidas por tarea, KPIs en vivo y toggles instantáneos de **DRY-RUN / LIVE** y **SvS ON / OFF**.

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

## Roadmap de instalación (Windows + BlueStacks 5)

### Opción rápida — Descargar Release compilada (sin instalar Rust)
1. Descarga `arista-bot-vX.Y.Z-windows-x64.zip` desde la pestaña **[Releases](https://github.com/tarenas65/arista-bot/releases)** y descomprímelo en cualquier carpeta (ej. `C:\AristaBot\`).
2. Asegúrate de tener **Python 3.12+** y **BlueStacks 5** (con ADB activado e instancias en `540×960`).
3. Ejecuta **`instalar-ocr.bat`** una sola vez para crear `.venv-win` con RapidOCR + DirectML GPU.
4. Ejecuta **`iniciar-dry-run.bat`** (modo seguro) o **`iniciar-live.bat`** (modo real). El panel se abrirá en `http://127.0.0.1:8800`.

### Opción completa — Compilar desde código fuente (6 fases)

Sigue estas **6 fases en orden** para pasar de un PC Windows limpio a tener **Arista Bot** compilado desde fuente con aceleración GPU.

### Fase 1 · Instalar herramientas base
- **Git para Windows:** [git-scm.com](https://git-scm.com/download/win)
- **Python 3.12+:** [python.org](https://www.python.org/downloads/) (marcar *"Add python.exe to PATH"*).
- **Rust (`rustup` + `cargo`):** [rustup.rs](https://rustup.rs/) (requiere *Visual Studio Build Tools* con carga de trabajo C++ para compilar en Windows).
- **BlueStacks 5:** [bluestacks.com](https://www.bluestacks.com/) (instancias Pie 64-bit).

### Fase 2 · Configurar BlueStacks 5 y ADB
1. En **BlueStacks → Ajustes → Avanzado**, activa **Android Debug Bridge (ADB)**.
2. Configura cada instancia en **Modo Retrato `540×960`** (160 DPI): reduce drásticamente el consumo de CPU/RAM para correr múltiples cuentas en paralelo; el bot escala automáticamente todas las coordenadas desde `1080×1920`.
3. Instala **Evony: The King's Return** (Google Play, paquete `com.topgamesinc.evony`) en tus instancias e inicia sesión normalmente.

### Fase 3 · Clonar el proyecto y preparar el worker OCR (GPU DirectML)
```powershell
git clone https://github.com/tarenas65/arista-bot.git
cd arista-bot

# Crear entorno virtual Python e instalar RapidOCR + DirectML GPU
python -m venv .venv-win
.\.venv-win\Scripts\pip.exe install -r requirements-windows.txt

# Verificar que la GPU DirectML está disponible (debe listar 'DmlExecutionProvider')
.\.venv-win\Scripts\python.exe -c "import onnxruntime as ort; print(ort.get_available_providers())"
```

### Fase 4 · Compilar y probar el motor Rust
```powershell
# Ejecutar tests unitarios (i18n ES/EN, escalado 540x960, filtro Auto-Join / Monthly Card)
cargo test --manifest-path rust\Cargo.toml

# Compilar binario optimizado de producción
cargo build --release --manifest-path rust\Cargo.toml
```

> **Rutas personalizadas:** si clonaste el repo fuera de `C:\Proyectos-agy\evobot\murder-bot`, define antes de arrancar:
> ```powershell
> $env:MURDERBOT_ROOT   = (Get-Location).Path
> $env:MURDERBOT_PYTHON = "$((Get-Location).Path)\.venv-win\Scripts\python.exe"
> ```

### Fase 5 · Primer arranque seguro (`DRY-RUN`) y configuración
1. Arranca el panel en modo simulación (sin realizar ningún toque en el juego):
   ```powershell
   .\rust\target\release\murderbot-rust.exe
   ```
2. Abre **`http://127.0.0.1:8800`** en tu navegador.
3. Pulsa **Detectar instancias** para importar automáticamente los puertos activos de `bluestacks.conf`.
4. Asigna a cada cuenta su **Perfil de Rol** (`Main`, `RallySetter`, `Farm`, `Gatherer`, `Trainer`) y ajusta Presets (I–VIII), burbujas y **Modo SvS**.
5. Comprueba en **Overview** y **Logs en Tiempo Real** que el OCR identifica correctamente las pantallas (`city`, `world_map`, `alliance_war`) y los temporizadores de escudo.

### Fase 6 · Paso a producción (`LIVE`)
1. Inicia primero **1 sola cuenta granja** y cambia el modo a **LIVE** (desde el panel o arrancando con `--live`):
   ```powershell
   # Modo LIVE (control manual de qué cuentas inician)
   .\rust\target\release\murderbot-rust.exe --live

   # Modo LIVE iniciando automáticamente todas las cuentas configuradas
   .\rust\target\release\murderbot-rust.exe --live --start-all
   ```
2. Verifica 2–3 ciclos completos en los logs en vivo (entrada a rallies, verificación de *March Setup* y cierre seguro de popups).
3. Una vez validado, activa el resto de instancias con **Iniciar todas**.

---

## Documentación

- **[FEATURES.md](./FEATURES.md)** — Detalle completo de todas las features, optimizaciones (ADB TCP, DirectML GPU, HUD Strip), protecciones anti-ban, los 6 perfiles de rol, las 13 tareas y las 7 páginas del panel.
- **[DESARROLLO.md](./DESARROLLO.md)** — Arquitectura interna, flujo Git, invariantes de seguridad, guía de OCR, escalado de pantallas, checklist de 6 pasos para nuevas actividades y *Evony Patch Playbook* (protocolo ante actualizaciones del juego).

---

## Estructura del repositorio

| Ruta | Descripción |
|---|---|
| `rust/crates/murderbot-adb/` | Cliente ADB TCP nativo y descubrimiento de instancias BlueStacks 5 |
| `rust/crates/murderbot-core/` | Motor Tokio, planificador, 13 tareas, i18n ES/EN, escalado UI y pool OCR |
| `rust/crates/murderbot-web/` | Servidor HTTP Axum y dashboard SPA embebido (`ui.html`) |
| `ocr_daemon.py` | Worker RapidOCR binario con aceleración GPU DirectML y caché LRU |
| `release/` | Scripts portables de instalación (`instalar-ocr.bat`) y arranque para el ZIP |
| `.github/workflows/release.yml` | Pipeline CI/CD de compilación y publicación de Releases Windows x64 ZIP |
| `i18n_ocr.py`, `scale_ui.py`, `adb_client.py` | Módulos Python de soporte y auto-tests offline |
| `docs/screenshots/` | Capturas de pantalla de la interfaz (sin cuentas conectadas) |
| `FEATURES.md` | Catálogo completo de funcionalidades y novedades |
| `DESARROLLO.md` | Guía de desarrollo, extensión de tareas y protocolo post-parche |

---

*Basado inicialmente en `vipulnsward/murder-bot` y reescrito para Windows multicuenta sobre motor nativo Rust + DirectML OCR.*
