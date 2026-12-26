# Arista Bot · Continuidad de la sesión

## Punto de partida
- [x] Auto Setter por poder y margen, seis marchas T11–T16 y Pan de niveles 1–7 con modo propio o automático. 78 pruebas pasadas en esa versión.
- [x] Informe y código publicados en la [rama de avance](https://github.com/tarenas65/arista-bot/tree/avance/auto-setter-marchas-pan). La rama principal sigue intacta.
- [x] Icono de Windows y panel comprobados en simulación. Se usa el ejecutable de rust/target/release. La carpeta release contiene otra versión.

## Buscador y cola del colectivo
- [ ] Terminar el centro por alianza o ciudad de la instancia que busca, con radio editable y ejemplo de 200 km. Verificar los límites reales del mapa, la escala y las coordenadas del jefe.
- [ ] Verificar la cola por colectivo y servidor. Caducidad individual a los 30 minutos, reserva única entre varios Auto Setter y retirada por victoria confirmada.
- [ ] Comprobar la navegación del mapa y el salto a coordenadas cuando el objetivo no está visible. El reconocimiento de fichas por sí solo no recorre el mapa.
- [ ] Ejecutar pruebas, compilar y actualizar la versión del panel. Guardar este avance en GitHub después de revisarlo.

## Validación en el juego
- [ ] Preparar TOM FARM como buscadora del colectivo 397, sin iniciar rallies. Confirmar si mantiene Unirse rápido. Elegir centro y X/Y reales.
- [ ] Cargar o configurar al menos una marcha válida en la cuenta que inicia rallies. No había marchas predeterminadas en los nueve perfiles revisados.
- [ ] Probar primero en simulación. Verificar un objetivo dentro, otro en el borde y otro fuera del radio. Comprobar dos iniciadores y que los servidores no se mezclan.
- [ ] Comprobar en una cuenta gratuita el aviso de Rally Monthly Card y la continuidad de la unión manual. Verificar también el envío real de tropas y Pan cuando se autorice la prueba.
- [ ] Mantener el aviso en el chat mientras no haya un canal móvil conectado.


## Actualización del buscador
- [x] Se añadieron campos por cuenta para el centro y el radio. Las coordenadas de la ciudad y de la alianza se introducen a mano. Se supone una unidad por km hasta validar la escala. El diagnóstico de simulación requiere una ficha visible.
- [x] Se conectaron las detecciones visibles a la cola y la reserva al último paso antes de enviar. La retirada por victoria requiere texto, tipo, nivel y coordenadas coincidentes. No hay lectura automática del buzón de informes.
- [x] Pasaron 81 pruebas de Rust, incluidas las de límite circular, reserva única, caducidad individual, cola con 85 objetivos y victoria sin ambigüedad.
- [ ] Pendiente de validar en Evony el origen, los tiempos y la navegación a objetivos fuera de pantalla. La versión que está abierta sigue siendo la de Auto Setter anterior a los cambios de la cola.
## Retomar desde otra conversación

Punto de guardado local del código en la rama **avance/auto-setter-marchas-pan**, commit **50bba42**. Auto Setter está en GitHub. La cola y el radio están en local. Pasaron 81 pruebas y se compiló en desarrollo. No se hicieron pruebas de envío en el juego.

Actualización técnica del 26 de diciembre: se compiló release y se instaló `release/arista-bot.exe`. Las pruebas actuales del núcleo completaron 77 casos sin fallos. El ejecutable fue arrancado temporalmente en modo seco y respondió en `127.0.0.1:8800` con HTTP protegido; el proceso ya fue detenido.

Se consolidaron los campos duplicados del panel: la zona de búsqueda se mantiene una sola vez en la pestaña Búsqueda, los generales de unión se mantienen una sola vez en Guerra y las coordenadas Hive antiguas dejaron de mostrarse junto a la zona nueva. Las nueve cuentas fueron detectadas por el JSON: TOMAS R3, THOMAS ROD, SANMAN CHEFI, SANDMAN TOM, TAMUM 397, LINK 66, TOM Jr, TOM FARM y NIJIIMA.

Versión 0.2.0.

Se creó el instalador limpio `dist/Arista-Bot-Setup-v0.2.0.exe` y una copia portátil en `Documentos/Arista Bot v0.2.0`. La instalación de prueba quedó con cero cuentas, cero colectivos, sin perfiles preestablecidos y con `dry_run=true`. También creó accesos directos seguros de inicio.

Se actualizó el estilo general hacia una consola oscura compacta inspirada en las referencias Evonex: barra lateral estrecha, tarjetas de instancia más pequeñas, cuatro columnas en escritorio y botones de acción reducidos sin cambiar las funciones.

Se añadieron en Guerra desplegables independientes para general principal, general asistente, configuración militar y configuración de servicio. La configuración se guarda por cuenta sin mezclar ambos apartados.

Se optimizó el consumo: el OCR usa dos procesos en vez de tres, las cuentas se ejecutan por lotes de dos, las capturas JPEG tienen menor peso y el panel deja de consultar cada 6 segundos para hacerlo cada 15 cuando está visible. La versión release incluye el icono "A" y tiene accesos directos en escritorio e Inicio; Windows puede requerir que el usuario confirme manualmente el anclado permanente a la barra de tareas.

Falta validar visualmente el diseño consolidado y revisar TOM FARM del colectivo 397 como buscadora sin iniciar ataques, con el centro de alianza o ciudad y un radio inicial de ejemplo de 200 km. Mantener la cola por colectivo, una única reserva por objetivo, caducidad de 30 minutos y retirada por victoria verificada. No activar marchas reales en la prueba de simulación.

## Lista final

### Cambios terminados
- Se añadió al desplegable de Rallies y al Panel por cuenta la opción «Buscador de jefes», junto a Iniciador, Se une a rally y Desactivada.
- Versión v0.2.0 compilada, etiquetada y publicada.
- Diseño compacto inspirado en Evonex.
- Campos duplicados retirados y generales por cuenta separados.
- Desplegables militar y de servicio por cuenta.
- Consumo reducido de OCR, capturas y refresco.
- Ejecutable con icono y accesos directos.
- Instalador NSIS limpio probado sin cuentas ni colectivos.

### Estado real actual
- El 26 de diciembre se activaron las nueve cuentas en modo real y `dry_run=false`.
- Se arrancó `release/arista-bot.exe` con `--live --start-all --no-browser`.
- Se conservaron copias de seguridad de `accounts_rust.json` y de la copia release antes del cambio.

### Pendiente manual
- Validar el diseño y el guardado por cuenta.
- Configurar TOM FARM sin iniciar rallies.
- Validar centro, radio, escala y navegación fuera de pantalla.
- Probar varios iniciadores y la separación de servidores.
- Verificar en Evony marchas, Rally Monthly Card y THOMAS ROD.

## Actualización del 25 de diciembre · Entidades y guardado

- En Jefes y entidades hay autoguardado por cuenta y lista, reintento, guardar cambios y guardar todo para borradores pendientes en modo manual. La plantilla incluye las dos listas y se aplica a una instancia elegida.
- Recoger entidades muestra hallazgos del colectivo, permite filtrar, reservar, liberar y confirmar recogida manual. No envía marchas ni compra. La cola vive en memoria, caduca a los 30 minutos y se pierde al reiniciar.
- Con búsqueda habilitada, colectivo válido y zona configurada se leen nombres marcados en cualquiera de las dos listas con coordenadas visibles. No hay recorrido automático del mapa. Validar las etiquetas y la asociación de coordenadas en capturas reales antes de usarlo.
- Pasaron 83 pruebas de Rust y las comprobaciones aisladas del panel. Tom Farm estaba en ciudad, sin búsqueda activa ni centro. El ejecutable release fue actualizado el 26 de diciembre; falta abrirlo y verificarlo sobre mapa en simulación sin iniciar tareas reales.
