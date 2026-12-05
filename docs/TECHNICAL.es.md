# Diseño técnico

[English](TECHNICAL.md) · **Español**

> Esta es la versión en español. La documentación primaria del proyecto está en inglés: [TECHNICAL.md](TECHNICAL.md).

Este documento explica cómo funciona el estimador de afinación y por qué está construido así. Es la
parte densa del proyecto; el [README](../README.md) cubre lo que necesita quien sólo quiere usarlo.

## El problema

Hay que estimar una sola cosa: **a qué frecuencia está afinada la música que suena**.

Suena simple y no lo es, por tres motivos que aparecieron durante el desarrollo:

1. **La música no es un seno.** Es un conjunto de parciales: la fundamental de cada nota más sus
   armónicos, varias notas a la vez, más percusión y ruido.
2. **El temperamento encierra una ambigüedad.** En 12-TET la octava son 12 semitonos iguales, y una
   desviación de +50 cents de una nota es indistinguible de −50 cents de la siguiente. Un A4 de 418 Hz
   y uno de 442.85 Hz generan **exactamente las mismas frecuencias**, en las mismas posiciones. No es
   un defecto numérico: son la misma señal física.
3. **El vibrato y la voz mueven la afinación** mientras se mide, así que un promedio lineal se sesga.

## La estimación

### Referencia centrada en 438 Hz

Cada parcial se expresa como una desviación en cents respecto de `REF_CENTER_HZ = 438.0`.

El dominio de una medida circular de ±50 cents abarca exactamente un semitono. Centrarlo en 440 Hz
dejaría el rango útil en `[427.5, 452.9]`, con 432 Hz casi al borde. Centrarlo en 438 Hz da
**`[425.53, 450.83]`**, que contiene holgado todo el rango operativo.

```
428 Hz → −40.0 c      440 Hz → +7.9 c       447 Hz → +35.5 c
432 Hz → −23.9 c      442 Hz → +15.7 c      450 Hz → +46.8 c
```

### Estadística circular sobre los parciales

No hay histograma de desviaciones ni búsqueda de hipótesis. Por cada hop con contenido tonal:

```
por cada parcial (freq, peso):
    cents = envolver(1200 * log2(freq / 438.0))        // en [−50, +50]
    θ     = cents * 2π/100
    c += peso * cos(θ);  s += peso * sin(θ);  w += peso

fasor del hop = (c/w, s/w)                              // magnitud ≤ 1
```

Ese fasor se acumula en el tiempo con una EMA de 0.85 s. La **concentración** resultante es el
estadístico R de Rayleigh: 0 para una distribución uniforme, tendiendo a 1 para un pico único.

```
r_time     = |EMA(fasor)| / EMA(peso)        → confianza
centro     = atan2(EMA_s, EMA_c)             → desviación media
A4         = 438.0 * 2^(centro/1200)
```

La media circular es correcta bajo vibrato porque las dos jorobas de la distribución quedan simétricas
respecto del centro que se está cantando, así que su promedio devuelve el centro.

### Bloqueo

Con ~1.1 s de material tonal se fija `locked_a4`, acumulando los fasores **en forma plana** (sin
decaimiento) para que cada ciclo del vibrato pese igual. Si `r_lock` no supera `confidence_thresh`, se
descarta y se sigue en bypass.

Ya bloqueado, una deriva menor a 6 cents se sigue suavemente; un cambio estable mayor dispara un
re-bloqueo a los 1.4 s, también promediando.

## Selección de parciales

Esta etapa es donde estaba la mayor parte del problema, y donde se concentraron las correcciones.

### Ventana Blackman-Harris de 4 términos

Hann deja los lóbulos laterales en −31.5 dB. Con magnitudes tan chicas cerca del piso, los microlóbulos
numéricos superaban el test de saliencia y entraban como parciales: un **seno puro reportaba 93
parciales**, 92 de ellos ruido de coma flotante.

Blackman-Harris los baja a **−92 dB**, lo que elimina el problema en origen. Además acorta el ancho
temporal efectivo de 85 ms a ~61 ms, lo que también ayuda con el vibrato.

### Compuerta absoluta

Antes de evaluar saliencia, se descarta todo pico por debajo de `max_mag * 0.01` (−40 dB del parcial
más fuerte) o de `1e-3`. El test de saliencia es una **ratio**, y una ratio sobre magnitudes
casi-cero puede ser alta. La compuerta absoluta no.

### Piso de ruido por percentil 40

El piso local se calcula sobre los 26 bins que rodean al pico, salteando 3 bins de guarda a cada lado
para no capturar el lóbulo principal. De esos 26 valores se toma el **percentil 40**.

La elección del percentil, y no del promedio, es deliberada: en un acorde de tríada mayor sobre 440 Hz,
la tercera está a ~110 Hz de la fundamental y la quinta a ~220 Hz — con un bin de 5.86 Hz, la vecina cae
**dentro** de cualquier ventana de ±13 bins y arrastra un promedio hacia arriba. Un percentil sigue
midiendo el piso real aunque haya varios parciales adentro.

Medido: con promedio, un acorde de 440 daba **62 picos y sólo 5 pasaban** (se perdían la tercera y la
quinta, justo la información que distingue un acorde de una nota sola). Con percentil 40 pasan **10**,
que son los tres tonos del acorde con sus armónicos.

### Sin filtro de armónicos

Los armónicos **no** se descartan. Entre 400 y 2400 Hz tienen 2×–5× mejor resolución en cents que la
fundamental, así que aportan precisión. Para que una nota sola no domine el conjunto, el peso se
comprime con `sqrt(mag / max_mag)`.

Se conservan los 32 parciales más fuertes.

### Compuerta de tonalidad por hop

Una compuerta adicional separa música de ruido antes de que el hop entre al acumulador:

```
tonal_ratio = Σ(mag[k−1]² + mag[k]² + mag[k+1]²) de los picos  /  Σ mag² de la banda 130–2400 Hz
```

Si `tonal_ratio < 0.15` o no hay parciales, el hop es no tonal y no aporta.

## Decisión de actuar

Un único punto, `apply_lock_decision()`, decide si el shifter corre. Todos los caminos de
`analyze_hop()` pasan por ahí, así que ninguna rama puede dejar el shifter encendido por descuido.

```rust
si locked_a4 es None                        → bypass
si a4 > target + deadzone
   && min_detect <= a4 <= max_detect        → activar, ratio = (target/a4).clamp(min_ratio, 1.0)
si no                                       → bypass
```

El techo `1.0` es una **guarda de dirección**: el ratio nunca puede superar 1.0, así que el plugin
sólo puede bajar el tono, jamás subirlo. Es imposible que suba la afinación de algo. El piso se deriva
de `max_detect_hz`, no es una constante.

## El pitch shifter

El estimador decide *si* y *cuánto*; el shifter hace el movimiento. Se reescribió porque el primer
diseño sonaba mal.

### Qué estaba mal en el diseño de dos cabezales

El shifter original corría dos cabezales separados 25 ms y los cruzaba con pesos `sin`/`cos`. Es un
shifter granular estándar, y es estándar porque en desplazamientos grandes los artefactos quedan
enmascarados. Acá el desplazamiento es mínimo: 440 → 432 Hz es 1.82 %. Un barrido completo del
cabezal tarda **2.75 s**, lo que significa que durante más de un segundo seguido la salida contiene
**dos copias de la señal separadas 25 ms**. 25 ms ya pasa el umbral de fusión psicoacústica: el oído
deja de oír un sonido y empieza a oír una segunda voz.

Con música con reverb se disimula. En diálogo seco de anime, con una banda sonora en 440 Hz
manteniendo el detector encendido, salta a la vista — exactamente el reporte que motivó esta
reescritura.

Medido con `tests/echo.rs`: **22 de 45 clics dejaron un fantasma al nivel del propio clic**.

Había una segunda fuente del mismo artefacto: la transición de bypass mezclaba la señal seca (0 ms)
con la wet (hasta 50 ms de retardo) mediante un suavizado de ~200 ms, así que cada entrada/salida
duplicaba la voz durante unos 600 ms.

### Qué hace ahora

Un solo cabezal, que deriva hacia atrás y se re-empalma hacia adelante.

```
ratio = 432 / A4          (0.9818 para 440 Hz)
inc   = 1 - ratio         0.0182 muestras de retardo extra por muestra

El piso del ratio se deriva de `max_detect_hz` (`max(target, max_detect)`) en vez de estar fijo, así
subir el parámetro no recorta la corrección en silencio; el techo `1.0` es lo que garantiza que la
afinación sólo baje.
```

El cabezal lee en `delay_a`, que crece `inc` por muestra: eso es lo que baja la afinación. Cuando llega
a `window_ms` (35 ms por defecto) se re-empalma hacia una posición anterior por correlación. Entre
empalmes hay exactamente una copia de la señal en la salida.

El empalme no es un corte ciego: `start_splice()` busca en los últimos 14 ms de audio mono ya grabado
la posición cuya forma de onda mejor correlaciona con lo que el cabezal está por leer (mínima suma de
diferencias al cuadrado), y cruza hacia ella en 10 ms. Como los dos puntos están en fase, el cruce Hann
suma unitario y no produce ni un hueco ni un pico.

La ventana de búsqueda mide **la mitad del retardo actual** del cabezal, de modo que el rango de salto
`[delay - search, delay]` cubre al menos una octava. Esa es la condición para que todo período hasta
`1 / delay` tenga un múltiplo dentro del rango. Una ventana fija deja un punto ciego: con 38 ms de
retardo y 14 ms de búsqueda el salto va de 23.9 a 37.9 ms, donde no entra ni el período de 19.6 ms de
un bajo de 51 Hz ni su doble de 39.2 ms, así que la correlación no tiene candidato en fase y la nota
se cancela parcialmente en cada empalme. Oscilación medida con un bajo de 51 Hz: **1.22 dB con
búsqueda fija, 0.29 dB con la regla de la octava.**

Además el empalme se agenda de forma oportunista: pasado el 75 % de la ventana, dispara apenas la
señal está en un valle local. El valle se juzga **relativo a una envolvente de 400 ms** (la rápida por
debajo del 30 % de la lenta), no contra un nivel absoluto: un umbral fijo o nunca dispara en un tema
masterizado bajo, o dispara todo el tiempo en uno fuerte, y empalmar varias veces por segundo se oye
como un pulso.

Costo: la búsqueda corre una vez cada ~1.5 s, enteramente en el stack, sin allocaciones.

### Transiciones

- **Al entrar**: el cabezal arranca en `delay_a = 4` muestras (0.08 ms) y el ratio sube desde 1.0.
  Con ese retardo la señal wet y la seca son el mismo audio, así que un fade Hann de 5 ms es
  inaudible.
- **Al salir**: fade de 15 ms de vuelta a la señal seca. No los 600 ms anteriores, que eran audibles.

## Restricciones de tiempo real

El plugin corre dentro de `audiodg.exe` vía Equalizer APO, en el servicio de audio de Windows. Eso
impone:

- **Cero asignaciones en `process_sample()` y `analyze_hop()`.** Todos los buffers son campos
  pre-dimensionados; el percentil ordena un array de 26 `f32` en el stack.
- **Sin suponer tamaño de bloque fijo.** El host entrega bloques variables, no potencias de 2.
- **Sin GUI.** El plugin es headless; los parámetros se exponen por la interfaz nativa del host.

Verificado compilando con la feature `assert_process_allocs` de nih-plug, que aborta si hay una
asignación dentro de `process()`.

## Defectos encontrados y corregidos

Se listan porque cada uno costó una ronda de medición y son fáciles de reintroducir.

| Defecto | Síntoma medido | Corrección |
| --- | --- | --- |
| Confianza por masa cerca del bin máximo | Depende de la estadística de orden: ruido 0.15–0.30, sines 0.14. **El ruido ganaba a los tonos** | Reemplazada por concentración circular |
| Rayleigh R sobre ventana de ±50 cents | Correcta en principio, pero su valor escala con el ancho angular: ensanchar la ventana la duplicó para ruido | Ventana fija y referencia centrada |
| Búsqueda de A4 de 204 cents | La grilla 12-TET se repite cada 100: **442 Hz y 417.19 Hz empataban exacto** y ganaba el primero del bucle. `detects_442` fallaba | Dominio de ±50 cents, centrado en 438 Hz |
| Pesos por saliencia (ratio) | En ruido, regularidades de 1 bin pesaban igual que un parcial real | Peso por exceso absoluto sobre el piso |
| Leak en la ruta no tonal | Ruido con `confidence = 0.0` y `is_shifting = true` | Punto único de decisión |
| Heap en el hilo de audio | `Vec::with_capacity()` dentro de `analyze_hop()`, 23 veces por segundo | Array fijo en el struct |
| Promedio lineal de cents | Se sesgaba al cruzar el borde de ±50 | Acumulación como fasor circular |

## Verificación

15 tests en tres suites:

**`tests/detection.rs`** — comportamiento del motor: detección de 440 y 442, bypass de material ya
en 432, rechazo de ruido blanco, passthrough bit a bit con `Bypass`, independencia del tamaño de bloque
(64/480/512/441/1024) y —el que importa— que **el audio renderizado queda realmente en 432 Hz**, medido
por FFT sobre la salida.

**`tests/echo.rs`** — el shifter no debe dejar una copia retrasada detrás de un transiente. Falla si
más del 5 % de los clics producen un fantasma por encima de -18 dB. Con el diseño de dos cabezales
medía 49 % de clics con fantasma al nivel del propio clic; con el de un solo cabezal, ninguno.

Un segundo test de la misma suite manda una nota de bajo de 51 Hz bajo un acorde en 440 Hz y mide
cuánto oscila el nivel de la nota respecto de la misma señal entrando: falla con ventana de búsqueda
fija (1.22 dB de exceso) y pasa con la regla de la octava (0.29 dB).

**`tests/safety.rs`** — la garantía que motiva el proyecto:
- Material de 426 a 434.5 Hz nunca se desplaza.
- Un track en 432 renderiza de vuelta en 432 (verificado por FFT).
- La corrección aterriza en el target y nunca lo sobrepasa.
- El vibrato no arrastra un track de 432 al rango de captura.
- Un error de estimación no puede meter material grave dentro del rango.

Mediciones de referencia (acorde temperado):

```
A4 real → detectado  conf   acción
432     → 431.6      0.95   bypass
435     → 434.6      0.95   bypass
436     → 435.6      0.95   −14 cents
440     → 439.6      0.95   −30 cents
444     → 443.6      0.95   −46 cents
447     → 446.6      0.95   −58 cents
448     → 447.6      0.95   bypass

ruido   →      —     0.00   bypass
vibrato ±30c en 432 → 432.4  0.46  bypass
vibrato ±30c en 440 → 440.4  0.43  −32 cents
```

## Zonas que este diseño no cubre

- **Menos de ~425.5 Hz**: la desviación se envuelve al otro extremo del círculo. Un A4 de 418 Hz se lee
  como 442.7. Es una identidad del temperamento, no un bug; el piso de captura en 435 Hz mantiene ese
  material a salvo en la práctica.
- **Más de ~450.8 Hz**: mismo límite por el otro lado.
- **Material sin parciales estables** (percusión pura, ruido, voz hablada): se detecta como no tonal y
  pasa sin procesar. Es el comportamiento buscado.