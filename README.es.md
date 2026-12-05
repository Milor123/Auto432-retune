<img src="assets/banner.svg" alt="Auto432 — retunes music to 432 Hz, only when the source is sharper" width="100%">

# Auto432

[English](README.md) · **Español**

> Esta es la versión en español. La documentación primaria del proyecto está en inglés: [README.md](README.md).

Plugin VST3 para Windows que escucha la música que está sonando, detecta a qué frecuencia está
afinada y la lleva a **432 Hz**… pero **sólo si está más arriba**. Si ya está en 432, no la toca.

Esa es toda la diferencia con los plugins que bajan todo sin mirar: no adivina, mide.

```
428–435 Hz   →  no la toca        (ya está en 432 o cerca)
436–447 Hz   →  la baja a 432     (440, 442, 444, 446…)
voz / ruido  →  no la toca        (no hay afinación que corregir)
```

**Dos plataformas, un mismo motor:**

| | Windows | Android |
| --- | --- | --- |
| Qué corrés | plugin VST3 en Equalizer APO | script EEL2 en JamesDSP |
| Carpeta | este README | [`android/`](android/README.md) |
| Cómo está verificado | 15 tests, FFT de la salida renderizada | a oído, en un teléfono real |

La versión de Windows es la que tiene mediciones detrás. El port de Android es traducción directa del
mismo motor; en [`android/README.md`](android/README.md) está exactamente qué está verificado y qué no.

> **Requisito en Windows:** necesitás un **Equalizer APO con soporte VST3**. El Equalizer APO oficial
> no carga plugins VST3. Ver [instalación](#instalación).

---

## Por qué este y no otro

Casi todo lo que retunea a 432 Hz funciona como un **pitch shifter fijo**: baja exactamente la misma
cantidad, sin importar qué esté sonando. Suena razonable hasta que te toca una canción que **ya venía
en 432**: la bajan a ~424 Hz y suena más grave de lo que debería. Y una voz hablada, un podcast o un
aviso del sistema también se bajan, que no tiene ningún sentido.

Auto432 mide primero. Esa es toda la diferencia:

| | Retune fijo | Auto432 |
| --- | --- | --- |
| Canción en 440 Hz | baja a 432 | **baja a 432** |
| Canción ya en 432 Hz | **la baja a ~424, la arruina** | la deja pasar, sin tocar un bit |
| Canción en 442 Hz | baja 32 cents de más, queda en 423 | mide y baja lo exacto |
| Voz, podcast, ruido | los baja también | los detecta como no tonales y los deja |
| Cambia de tema | sigue aplicando el mismo desplazamiento | re-mide en ~1.4 s |

El respaldo está en la arquitectura, no en la buena voluntad: el rango de captura arranca en 435 Hz y
el ratio de corrección tiene techo en `1.0`, así que **el plugin no puede subir la afinación
ni bajar algo que ya esté en el objetivo**. Hay tests que lo verifican midiendo el audio renderizado
por FFT.

Si querés el detalle de cómo mide, está en [`docs/TECHNICAL.md`](docs/TECHNICAL.md). Para compilar,
testear o entender las decisiones de implementación, [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md).

## Instalación

Dos pasos. El segundo es un doble clic.

### 1. El host: Equalizer APO con VST3

El Equalizer APO original **no soporta VST3**. Necesitás un fork que sí:

**[Mixomo/EqAPO64_with_VST3_support](https://github.com/Mixomo/EqAPO64_with_VST3_support/releases)** —
descargalo e instalalo desde su página de Releases. Es con el que se probó este plugin.

¿Ya lo tenés? Fijate si existe este archivo:

```
C:\Program Files\EqualizerAPO\EqApoOutProcHost.exe
```

Ese ejecutable es el host de plugins out-of-process, que sólo trae el fork con VST3. La carpeta
`VSTPlugins\` **no** sirve como prueba: el Equalizer APO oficial también la crea.

### 2. El plugin: descargar y doble clic

1. Descargá `auto432-vst3.zip` de [Releases](../../releases).
2. **Descomprimí el zip completo** en cualquier lado, y hacé doble clic en **`Install-Auto432.cmd`**.

Eso es todo. El instalador copia el plugin donde Equalizer APO lo busca, verifica que tu build
soporte VST3, lo engancha en la configuración y comprueba el resultado. Maneja actualizaciones
(incluso cuando el servicio de audio tiene el archivo bloqueado) y sabe deshacerse.

No descarga ni instala nada a tus espaldas. Es PowerShell en texto plano que podés leer antes de
correrlo, y sólo toca la carpeta del plugin y un archivo chico en la configuración de Equalizer APO.
Todo archivo que modifica lo respalda antes con un timestamp.

Para sacarlo después, doble clic en `Uninstall-Auto432.cmd`.

### Si preferís agregarlo a mano

El instalador lo hace por vos, así que esto sólo hace falta si falló o si preferís hacerlo vos.
Hay una trampa que conviene conocer.

El campo **VST plugin** de Equalizer APO tiene un botón de buscar (`...`). **No va a encontrar este
plugin.** Un plugin VST3 es una *carpeta*, y ese botón abre un selector de archivos. Pegá la ruta:

```
%LOCALAPPDATA%\Programs\Common\VST3\auto432.vst3
```

<img src="assets/eqapo-path-field.png" alt="Configuration Editor de Equalizer APO: el campo VST plugin resaltado con la ruta pegada y el botón de carpeta tachado" width="520">

Si lo apretás igual, el campo queda vacío o apuntando a un archivo que no hace nada. Es la razón más
común por la que el plugin "no aparece" en la lista.

<details>
<summary><b>Instalación manual</b> (si preferís hacerlo vos)</summary>

**Opción A — release ya compilado**

1. Descargá `auto432-vst3.zip` de [Releases](../../releases).
2. Extraé la carpeta `auto432.vst3` en:
   ```
   %LOCALAPPDATA%\Programs\Common\VST3\
   ```
   La ruta completa suele ser `C:\Users\<tu usuario>\AppData\Local\Programs\Common\VST3\`. Ojo con la
   de `%LOCALAPPDATA%`, no `C:\Program Files\Common Files\VST3`.
3. Tiene que quedar así:
   ```
   auto432.vst3\Contents\x86_64-win\auto432.vst3
   auto432.vst3\Contents\Resources\moduleinfo.json
   ```
4. Abrí **Equalizer APO → Configuration Editor**.
5. **+** → **Plugins** → **VSTPlugin**.
6. En el campo **VST plugin**, **pegá la ruta de la carpeta** — no aprietes el botón de los puntos
   suspensivos (...):

   ```
   C:\Users\<tu usuario>\AppData\Local\Programs\Common\VST3\auto432.vst3
   ```

   Pegá la ruta; **no aprietes el botón de buscar** (ver [más arriba](#si-preferís-agregarlo-a-mano)).

7. Guardá.

**Opción B — compilar desde el código**

Un bloque único al final: [Compilar desde el código](#compilar-desde-el-código).

> Si el plugin no aparece en la lista, revisá que hayas copiado la carpeta completa, incluido
> `Contents\Resources\moduleinfo.json`. Sin ese archivo el host no lo lista.
>
> Instalar a mano y después correr el instalador es seguro: detecta la entrada existente y la mueve,
> en vez de agregar una segunda copia del plugin.

</details>

## Parámetros

| Parámetro | Default | Qué hace |
| --- | --- | --- |
| **Target A4** | 432 Hz | Afinación a la que se baja. |
| **Min Detect** | 435 Hz | Piso del rango. Debajo de esto no se toca. Es tu red de seguridad. |
| **Max Detect** | 447 Hz | Techo del rango (cubre 440, 442, 444, 446). |
| **Deadzone** | 2 Hz | Margen alrededor del target que se considera "ya está bien". |
| **Confidence** | 0.25 | Cuánta certeza necesita para actuar. Subilo si se dispara con voz sobre música. |
| **Window** | 38 ms | Hasta dónde puede derivar el cabezal de lectura antes de re-empalmarse. Menos = menos latencia, empalmes más seguidos. |
| **Bypass** | off | Passthrough bit a bit. |

**Los defaults están pensados para no tocar nada que ya esté en 432.** Si querés ajustar, `Min Detect`
es el parámetro que te protege: cualquier cosa que se detecte por debajo de ese valor pasa sin
procesar.

## Verificar que funciona (opcional)

El proyecto incluye un monitor que muestra, en vivo, en qué afinación está lo que suena en tu PC.
Sirve para ver qué haría el plugin antes de cargarlo, o para confirmar que está trabajando.

**Es opcional.** El plugin no lo necesita: compilado, funciona solo.

**Doble clic en `Monitor-432.cmd`.** La primera vez te pregunta qué salida de audio escuchar y listo.
Si no tenés `uv` ni Python, el propio script te dice el único comando que hay que correr.

<img src="assets/monitor-preview.png" alt="Auto432 monitor: output selection menu, then a live A4 reading of 432.80 Hz with confidence 0.65, state 'already at 432 (untouched)'" width="720">

| Color | Significa |
| --- | --- |
| Verde | ya está en 432 — no la toca |
| Cian | la bajaría, e indica cuántos cents |
| Amarillo | zona gris (433–435), no arriesga |
| Gris | voz, ruido o silencio |

El monitor imprime en inglés porque es una herramienta del repo. El plugin en sí no tiene texto.

Para correrlo sin el menú, o desde otra máquina:

```powershell
# con uv, sin instalar nada más
uv run tools/a4_monitor.py

# o eligiendo la salida
uv run tools/a4_monitor.py --list
uv run tools/a4_monitor.py --device "PA248QV"
```

Más detalle en [`tools/README.md`](tools/README.md).

## Android (JamesDSP)

Hay un port del mismo motor para Android, como un único script EEL2 que corre dentro de
[JamesDSP](https://github.com/james34602/JamesDSPManager):

```
android/auto432_adaptativo.eel
```

Mismo estimador, mismo shifter de un solo cabezal, mismos parámetros. Se instala desde el panel
**LiveProg** de JamesDSP. Instrucciones completas y un relato honesto de qué está verificado y qué no
en [`android/README.md`](android/README.md).

Dos cosas a tener en cuenta de entrada: necesita una compilación de JamesDSP con las funciones nativas
`fft_real` / `fft_permute` (las actuales las tienen), y **nada en Android está medido numéricamente** —
ahí no hay un lector de Hz comparable al monitor de acá arriba. Se confirmó que anda bien y que no tiene
el artefacto de doble voz, escuchándolo en un dispositivo real.

## Cómo funciona

Analiza el audio en ventanas de 8192 muestras (~171 ms) y busca los **parciales espectrales** — los
picos tonales que forman las notas. Cada parcial aporta una desviación en cents respecto de una
referencia de 438 Hz, y la concentración circular de esas desviaciones indica qué tan afinado y qué
tan tonal es lo que suena.

Si la estimación es firme y cae en el rango de captura, aplica `432 / A4` con un pitch shifter de
potencia constante. Si no, pasa el audio sin tocar.

Los detalles de diseño, y los defectos que se encontraron y corrigieron durante el desarrollo, están
en [`docs/TECHNICAL.md`](docs/TECHNICAL.md).

## Límites conocidos

- **El pitch shifter es para escucha**, no para masterizar. En piano solo o voz muy expuesta puede
  oírse. Mejorarlo (por ejemplo con `signalsmith-stretch`) está en la lista.
- **Agrega latencia** de unos 19 ms en promedio (hasta 38 ms, según dónde esté el cabezal).
  Irrelevante para escuchar música, y suficientemente chica para no desincronizar labios.
- **Equalizer APO ignora la latencia reportada**, así que no hay compensación automática.
- **No distingue tonalidades.** Por debajo de ~425 Hz y por encima de ~450 Hz la medición se vuelve
  ambigua por construcción del temperamento (418 Hz y 442.85 Hz son la misma señal). Esas zonas se
  dejan pasar.
- **Sólo Windows x64.** Usa `nih-plug`, que también compila para Linux/macOS, pero este proyecto se
  probó únicamente en Windows con Equalizer APO.

## Estado

`v0.3.0` — el motor DSP está terminado y cubierto por 15 tests. La carga dentro de Equalizer APO se
verificó manualmente; el plugin se instancia en un proceso aparte del host.

## Créditos

- [nih-plug](https://github.com/robbert-vdh/nih-plug) — framework de plugins en Rust.
- [rustfft](https://github.com/ejmahler/RustFFT) — FFT.
- La estimación se apoya en estadística circular sobre parciales (Dressler & Streich), con la
  métrica de tonalidad por compuerta de energía.

## Compilar desde el código

Copiá y pegá. Necesitás **Rust** (con `rustup`) y **Visual Studio Build Tools** con el workload de
C++, porque el target es MSVC. Si tenés `scoop`:

```powershell
scoop install rustup
rustup default stable-x86_64-pc-windows-msvc
scoop install visualstudio2022buildtools
```

Después, todo de una:

```powershell
git clone https://github.com/Milor123/Auto432-retune.git
cd Auto432-retune

cargo test --release                                  # 15 tests
cargo xtask bundle auto432 --release                  # genera el plugin

# instalar en la carpeta donde lo busca Equalizer APO
$dest = "$env:LOCALAPPDATA\Programs\Common\VST3"
New-Item -ItemType Directory -Force -Path $dest | Out-Null
Copy-Item -Recurse -Force "target\bundled\auto432.vst3" $dest
```

El plugin queda en `%LOCALAPPDATA%\Programs\Common\VST3\auto432.vst3`. Abrí el Configuration
Editor de Equalizer APO y agregalo desde **+ → Plugins → VSTPlugin**.

Si `cargo xtask` no se reconoce como comando, el alias no se cargó: corré
`cargo run --package xtask -- bundle auto432 --release`, que hace lo mismo.

Un detalle que no es obvio: `cargo xtask` **no** genera `Contents/Resources/moduleinfo.json`, y sin
ese archivo el host no lista el plugin. Después de bundlear, corré:

```powershell
python tools/finish_bundle.py
```

Guía completa de desarrollo en [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md).

## Licencia

MIT — ver [LICENSE](LICENSE).