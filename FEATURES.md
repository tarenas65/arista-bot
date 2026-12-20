# Funcionalidades y Novedades — Arista Bot

Guía completa de **todas las características, optimizaciones de rendimiento, protecciones de seguridad y herramientas** integradas en **Arista Bot**.

---

## 1. Motor Nativo en Rust y Optimizaciones de Rendimiento

Arista Bot sustituye el bucle monoinstancia en Python por un motor nativo compilado en **Rust (`Tokio` + `Axum`)** diseñado para operar **9 o más instancias de BlueStacks 5** en paralelo sobre Windows:

| Mejora | Cómo funciona | Impacto |
|---|---|---|
| **Cliente ADB TCP nativo** (`murderbot-adb`) | Habla directamente con el servidor ADB (`127.0.0.1:5037`) mediante el protocolo binario oficial en lugar de lanzar `adb.exe` / `HD-Adb.exe` por cada comando. | Elimina el overhead de creación de procesos Windows en cada captura, tap y swipe. |
| **Pool paralelo 3× RapidOCR** (`ocr_worker.rs`) | Mantiene 3 procesos persistentes de `ocr_daemon.py` en paralelo con reparto sin contención (sin GIL de Python ni cola única). | Permite escanear y operar hasta 3 instancias simultáneamente sin bloqueos. |
| **Pipe binario RGBA *zero-disk*** | Envía el framebuffer crudo RGBA por `stdin` con una cabecera de 28 bytes (sin escribir imágenes a disco ni codificar/decodificar JPEG). | Latencia mínima de E/S y cero desgaste de disco SSD. |
| **Aceleración GPU DirectML** (`onnxruntime-directml`) | Activa automáticamente `DmlExecutionProvider` en GPUs Windows (NVIDIA/AMD/Intel). | Reduce la inferencia RapidOCR de **~386 ms a ~72 ms** por frame. |
| **Modo HUD Strip (`OCR2`)** | Recorta y pega únicamente el **42% superior** (cabeceras, escudo, desconexión) y el **26% inferior** (Alliance, Mail, coordenadas `X:Y`), remapeando las coordenadas `Y`. | ~2× más rápido para sondeos de estado, escudo y pantalla actual. |
| **Recortes ROI (`OCR1`) + `fast_ocr`** | En bucles críticos (p. ej. lista de rallies y *March Setup*) solo escanea la franja exacta de interés, saltándose `pidof` y compresión JPEG. | Respuesta inmediata al unirse a rallies rápidos. |
| **Caché LRU `blake2b` + caché `pidof`** | 64 entradas de caché por hash submuestreado en `ocr_daemon.py` (<0.3 ms si la pantalla no cambió) y caché de `pidof` de 30 s en `engine.rs`. | Ahorro drástico de CPU/GPU en pantallas estáticas. |
| **Escalado dinámico (`scale_ui`)** | Todas las coordenadas y cajas se definen en `1080×1920` y se escalan en tiempo real al tamaño del frame (`540×960`, `720×1280`, etc.). | Permite correr 9+ instancias a `540×960` con bajo consumo de RAM/CPU. |
| **Binario portable + Release ZIP** | `murderbot-rust.exe` autodetecta `ocr_daemon.py` y `.venv-win` junto al ejecutable; GitHub Actions genera un ZIP listo para usar. | Instalación sin necesidad de compilar Rust en el equipo destino. |

---

## 2. Seguridad, Anti-Ban y Protecciones

- **Toques humanizados (`human_tap`):** cada pulsación aplica un desplazamiento aleatorio con distribución acampanada (*center-biased*, ±6 px), duración de presión variable (**45–135 ms**) y pausas humanas entre acciones.
- **Protección Anti-*Auto-Join* y *Rally Monthly Card*:**
  - `RALLY_STRIP_REF` (`y ≤ 1650`) y `parse_join_buttons` (`y ≤ 1640`) excluyen estrictamente la barra inferior *Auto-Join*.
  - Antes de pulsar Preset o *March*, el bot verifica por OCR que la pantalla de **March Setup** se haya abierto realmente (`is_march_setup`). Si el rally expiró o no abrió, nunca pulsa abajo a la derecha a ciegas.
  - `dismiss_popup()` cierra popups de *Rally Monthly Card*, ofertas y diálogos de salida con una cascada segura en 3 niveles (Android Back → X superior derecha → X de modal centrado), sin tocar nunca botones de compra.
- **Gem-Safe:** jamás pulsa `Buy` / `Comprar` / `Subscribe` / `Suscribirse`. El único gasto de gemas opcional está acotado por `max_gemas` en la renovación de escudo.
- **Disconnect-Safe:** si detecta cualquier aviso de desconexión (`disconnected`, `desconectado`, `otro dispositivo`, `someone login`), pausa la cuenta inmediatamente y **nunca** pulsa *Quit / Salir*.
- **Protección SvS (`SvS ON`):** cuando está activada desde el panel, bloquea automáticamente la tarea de recolección (`recolectar`) para no sacar tropas fuera de la burbuja.
- **Modo `DRY-RUN` por defecto:** permite observar capturas, OCR, pantallas y logs sin realizar un solo toque hasta activar `LIVE`.

---

## 3. Multicuenta, Idiomas y Perfiles de Rol

### Descubrimiento automático de BlueStacks 5
- Lee `C:\ProgramData\BlueStacks_nxt\bluestacks.conf` para importar automáticamente todas las instancias (nombre de ventana, puerto ADB, resolución y DPI) y comprueba cuáles están online.
- También permite agregar instancias manualmente por puerto desde el panel.

### Motor OCR Bilingüe (Español + Inglés)
- Reconoce automáticamente la interfaz tanto en **español (`es-ES`)** como en **inglés (`en-US`)** (`Auto ES/EN`).
- Normaliza tildes/diacríticos y tolera palabras pegadas típicas de `540×960` (`AllianceWar`, `TruceAgreement`, `MonsterWar`, `RallyMonthlyCard`).
- Reconoce **17+ jefes** con sus alias en ambos idiomas: *Ymir, Cerberus/Cerbero, Hydra/Hidra, Bayard/Bayardo, Pan, Viking/Vikingo, Golem, Griffin/Grifo, Ifrit, Kamaitachi, Pharaoh/Faraón, Baphomet/Bafomet, Typhon/Tifón, Sphinx/Esfinge, Witch/Bruja, Pumpkin/Calabaza, Warlord/Señor de la Guerra*.

### 6 Perfiles de Rol en 1 clic
Cambiar el rol de una cuenta reconfigura automáticamente su modo y tareas recomendadas:

| Rol | Modo | Rallies | Boss Hunt | Recolectar | Escudo | Estamina | Mantenimiento |
|---|:---:|:---:|:---:|:---:|:---:|:---:|:---:|
| **👑 Principal (`main`)** | `jefes` | ✅ | ✅ (`rally`) | ❌ | ✅ | ✅ | Ayuda + Diarias |
| **🐉 Setter Jefes (`rally_setter`)** | `jefes` | ✅ | ✅ (`rally`, radio 50) | ❌ | ✅ | ✅ | Configurable |
| **🌾 Granja Rally (`farm`)** | `rally` | ✅ | ❌ | ❌ | ✅ | ✅ | Ayuda + Diarias + Recaudar + Belleza |
| **⛏ Recolector (`gatherer`)** | `recolectar` | ❌ | ❌ | ✅ | ✅ | ❌ | Ayuda |
| **🐎 Entrenador T1 (`trainer`)** | `rally` | ✅ | ❌ | ❌ | ✅ | ❌ | Entrenar T1 activo |
| **⚙ Personalizado (`custom`)** | Libre | Libre | Libre | Libre | Libre | Libre | Totalmente manual |

---

## 4. Las 13 Tareas Automatizadas

Cada instancia gestiona temporizadores independientes (`last_task_ts`) respetando el siguiente orden de prioridad:

1. **Auto-Shield (`escudo`):** comprueba el tiempo restante de *Truce Agreement* (`2d 17:30` / `05:12:00`) cada `cada_minutos` y aplica el escudo configurado (`8h`, `24h`, `3d`, `7d`) cuando baja de `horas_antes` (con objetos propios o gemas dentro de `max_gemas`).
2. **Auto-Join Rallies (`rally`):** navega a *Alliance War → Monster War*, filtra botones *Join/Unirse* válidos, selecciona Preset (`I`–`VIII`), respeta `por_vuelta` y `reserva_marchas`, admite filtro *Solo Jefes* y **plantilla masiva para aplicar a todas las Granjas en 1 clic**.
3. **Caza de Jefes & Auto-Setter (`boss_hunt`):** escanea el Mapa del Mundo en torno a las coordenadas de la alianza (`hive_x`, `hive_y`, `radio_alianza`), respeta `reserva_estamina`, y lanza **Crear Rally** (5 / 10 / 30 / 60 min) o ataque **Solo** con el Preset elegido sobre la lista de jefes seleccionada.
4. **Recolección de Recursos (`recolectar`):** busca nodos de Comida, Madera, Piedra o Hierro (nivel mín/máx) y envía marchas con Preset. **Bloqueada automáticamente si SvS está activo.**
5. **Auto-Stamina (`estamina`):** lee `actual/máximo` en el perfil de Monarca cada `cada_minutos`; si baja de `minimo_pct`, recarga usando exclusivamente objetos propios del inventario.
6. **Ayuda de Alianza (`ayuda`):** entra en Alianza y pulsa *Help All / Ayudar a todos* cada `cada_horas`.
7. **Recompensas Diarias (`diarias`):** abre Misiones/Actividades y reclama recompensas (*Claim All*) cada `cada_horas`.
8. **Cofres de Inventario (`cofres`):** abre cofres del inventario pulsando únicamente botones *Open/Abrir* (nunca *Buy*).
9. **Recaudación de Oro (`recaudar`):** ejecuta *Free Levy / Recaudar* de forma periódica.
10. **Belleza (`belleza`):** gestiona visitas/regalos periódicos configurables (`regalos`).
11. **Ruleta (`ruleta`):** ejecuta tiradas periódicas (*Spin / Tirar*).
12. **Entrenamiento T1 (`entrenar`):** entrena tropas T1 con configuración de `meta_caballos`, `por_tanda` y `max_ciclos`.
13. **Mercado Negro (`mercado`):** refresca/opera el Mercado Negro respetando un tope configurable (`max_gemas_dia`).

---

## 5. Panel Web — Arista Bot Control Center (7 Páginas)

Servido localmente en `http://127.0.0.1:8800` con diseño oscuro **Ant Design 5** (desplegables de Presets `I`–`VIII`, interruptores tipo switch, KPIs en vivo y cero dependencias externas de build):

1. **Overview · Cuentas:** tarjetas por instancia con miniatura en vivo, indicador de estado/pantalla/burbuja, selector de rol, modo rápido (`Rallies` / `Jefes` / `Recolec.`), mini-KPIs, píldoras de activación rápida de tareas, editor inline de ajustes, detección de BlueStacks, configuración global y feed de *Actividad en vivo*.
2. **Imperio · Recursos y Escudos:** tabla panorámica de coordinación con barras de progreso de burbuja (verde/ámbar/rojo según horas restantes), estado de Evony (`UP`/`DOWN`), pantalla actual, contadores y lectura OCR reciente por cuenta.
3. **Gestión de Rallies:** configuración por cuenta de Auto-Join, Preset (`I`–`VIII`), marchas por vuelta, reserva libre, tropa T1 y *Solo Jefes*, más barra superior para **aplicar la plantilla a todas las Granjas** de una sola vez.
4. **Caza de Jefes & Setter:** tabla dedicada para activar caza de jefes en cualquier cuenta, elegir modo (*Crear Rally* / *Solo*), temporizador de rally, Preset, radio de alianza (`15`–`300` tiles), coordenadas `Hive X / Y` y reserva de estamina.
5. **Escudos, Granja y T1:** panel 24/7 unificado para *Auto-Shield* (tipo y horas de renovación), recolección (con aviso SvS), umbral de estamina, ayuda, diarias y entrenamiento T1.
6. **Plantillas (`540×960`):** recortador visual interactivo sobre la captura real de cualquier instancia para guardar plantillas PNG personalizadas en `templates_custom/`.
7. **Logs en Tiempo Real:** consola filtrable por cuenta y por nivel (`✔ Hecho`, `⚠ Avisos`, sistema).
