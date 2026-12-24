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

Punto de guardado local del código en la rama **avance/auto-setter-marchas-pan**, commit **50bba42**. Auto Setter está en GitHub. La cola y el radio están en local. Pasaron 81 pruebas y se compiló en desarrollo. El panel abierto usa la compilación anterior. No se hicieron pruebas de envío en el juego.

Siguiente paso: compilar en release, verificar el acceso anclado y abrir en simulación. Revisar TOM FARM del colectivo 397 como buscadora sin iniciar ataques, centro de la alianza o ciudad de la buscadora y radio de ejemplo de 200 km. Falta implementar el salto a coordenadas fuera de pantalla y validar la escala. Mantener la cola por colectivo, una única reserva por objetivo, caducidad de 30 minutos y retirada por victoria verificada. No activar marchas reales en la prueba de simulación.

## Actualización del 25 de diciembre · Entidades y guardado

- En Jefes y entidades hay autoguardado por cuenta y lista, reintento, guardar cambios y guardar todo para borradores pendientes en modo manual. La plantilla incluye las dos listas y se aplica a una instancia elegida.
- Recoger entidades muestra hallazgos del colectivo, permite filtrar, reservar, liberar y confirmar recogida manual. No envía marchas ni compra. La cola vive en memoria, caduca a los 30 minutos y se pierde al reiniciar.
- Con búsqueda habilitada, colectivo válido y zona configurada se leen nombres marcados en cualquiera de las dos listas con coordenadas visibles. No hay recorrido automático del mapa. Validar las etiquetas y la asociación de coordenadas en capturas reales antes de usarlo.
- Pasaron 83 pruebas de Rust y las comprobaciones aisladas del panel. Tom Farm estaba en ciudad, sin búsqueda activa ni centro. Siguen pendientes actualizar el ejecutable en uso y probar sobre mapa en simulación. No iniciar tareas reales.
