# Arista Bot · Informe de cambios y validación

**Estado** — Compilación local de Windows verificada. Las 78 pruebas automatizadas pasaron. Falta validar la ejecución en Evony. No se han enviado marchas como parte de esta comprobación.

## Inicio de rallies con Auto Setter

En **Jefes y Entidades**, cada instancia que inicia rallies puede guardar seis marchas numeradas. Cada número corresponde al preajuste de Evony. Las formaciones incluyen caballería, arqueros o tierra de T11 a T16, cantidad base, máximo, general principal y asistente opcional. Los niveles T11 a T16 corresponden a las tropas.

Para los jefes normales, semanales y de evento marcados en la lista de Auto Setter, el motor compara las marchas guardadas. Calcula la cantidad requerida con el poder estimado y el margen del colectivo. Descarta las que excedan su máximo y elige la que necesita menos tropas, respetando la base. En empate elige el número más bajo. Si no alcanza ninguna, omite el rally. Sin predeterminadas se conservan las reglas individuales anteriores.

### Pan de niveles 1 a 7

| Variante detectada | Tropa admitida |
|---|---|
| Distancia | Tierra |
| Tierra | Caballería |
| Caballería | Arqueros |

Cada variante admite formación propia de cantidad fija o selección automática por poder. Cambiar a automática conserva la formación propia. La selección automática considera únicamente las marchas compatibles. Si no hay una válida, no se envía. La opción de una T1 se gestiona aparte.

## Unión manual y cuentas gratuitas

La unión manual y el inicio de rallies tienen listas y ajustes separados. Ante la renovación de Rally Monthly Card, Arista cancela el aviso o vuelve atrás. Si el Auto-Join estaba habilitado en Arista, se desactiva para esa cuenta y se registra el aviso. La preferencia manual se conserva. No se compra la tarjeta ni se pulsa Stop en Evony.

## Verificación y entrega

- Pasaron las 78 pruebas de Rust con `cargo test --workspace --no-fail-fast`. Las cuatro pruebas de Auto Setter incluyen las tres variantes de Pan, sus siete niveles, la recuperación de la formación propia, T11, límites y margen.
- Se comprobó el renderizado de ambos modos del editor y se compiló con `cargo build --release`. Quedan advertencias de compilación sobre visibilidad y código sin uso.
- El acceso anclado de Windows apunta a `rust/target/release/arista-bot.exe`. Se verificó el proceso nuevo y la respuesta del panel local. La configuración de arranque estaba en simulación. La copia de `release/` es independiente.
- No se incluyen credenciales, configuraciones de cuentas, archivos de registro ni ejecutables en este informe.

## Comprobaciones pendientes antes del uso real

1. Cargar un perfil con formaciones o guardar marchas en una instancia de prueba. Verificar los generales y los preajustes del juego. Comprobar la persistencia tras reiniciar.
2. Probar un jefe normal, uno semanal y uno de evento. Comparar la estimación de poder, margen y cantidad elegida. Validar que se omite un objetivo excesivo.
3. Probar las tres variantes de Pan en ambos modos. Comprobar los casos sin marcha compatible y sin identificación de variante.
4. Comprobar el cierre del aviso de compra en una cuenta gratuita y verificar el aviso del panel.
5. Validar el buscador por coordenadas, los límites del mapa y la entrega del objetivo a la instancia que inicia el rally. Las dimensiones del mapa siguen sin confirmar.
