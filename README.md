<p align="center"><img src="assets/kyfa-logo.png" alt="Kyfa" width="420"></p>

Kyfa - mezclador de audio, cambio de dispositivos, motor virtual, EQ y clips (Windows y Linux)
=============================================================================================

DESCARGAR
---------
En la pagina de Releases del repositorio (https://github.com/MiguelMaca/kyfa/releases):

- "Kyfa vX.Y.Z (develop)": la ultima compilacion de la rama develop (se actualiza sola
  con cada cambio). Las versiones estables se llaman "Kyfa vX.Y.Z".

Windows 10/11
  kyfa-windows-x64.zip  -> descomprime y abre kyfa.exe (o baja kyfa-windows-x64.exe
  suelto). Para los clips, pon ffmpeg.exe junto a kyfa.exe o en el PATH.

Linux (x86_64, PulseAudio o PipeWire)
  Debian / Ubuntu / Mint / Pop!_OS:
      sudo apt install ./kyfa_amd64.deb
  Cualquier otra distro (Fedora, Arch, openSUSE...):
      tar xzf kyfa-linux-x86_64.tar.gz
      cd kyfa && ./install.sh          (instala en ~/.local, sin sudo)
      ./install.sh --uninstall         (para quitarlo)
  Programas que usa (el .deb los instala o recomienda):
      pactl y pacat   -> pulseaudio-utils (Debian/Ubuntu/Fedora) o libpulse (Arch)
      ffmpeg          -> para los clips
      xrandr, zenity  -> elegir pantalla y carpeta (opcionales)

KYFA EN LINUX
-------------
Funciona con PulseAudio y con PipeWire (pipewire-pulse, lo normal en Ubuntu 22.10+,
Fedora y Arch). Que hace y que no:
- SI: mezclador por categorias (volumen y silencio por programa), "Sale por"
  (mandar una categoria a otro dispositivo), cambiar la salida y el microfono
  predeterminados, volumen/silencio del microfono, clips de pantalla con ffmpeg
  (x11grab + audio del sistema y tu voz) y reproductor de clips.
- NO (son de Windows): motor "Kyfa virtual" / dispositivo VB-CABLE, ecualizador
  aplicado (en Linux usa EasyEffects), atajos globales de teclado, medidores
  de nivel en vivo y audio de clips separado por programa.
- Clips en Wayland: x11grab solo ve las apps de XWayland. Para grabar la
  pantalla completa inicia sesion en X11 ("Ubuntu en Xorg").
- Configuracion: ~/.config/kyfa/config.toml. Clips: ~/Videos/Kyfa.

(Antes se llamaba Onda, y antes AudioDeck. La configuracion sigue en
%APPDATA%\Onda para no perder nada; el ejecutable ahora es kyfa.exe. Si tu
dispositivo virtual se llamaba «Onda», Kyfa lo renombra solo a «Kyfa».)

DISENO: modo nocturno con barra lateral (Mezcla, Dispositivos, Ecualizador,
Clips, Audio del clip, Actividad), el micro y Configuracion abajo. Atajos,
carpeta de clips y "Transmision sin eco" estan en Configuracion.

QUE HACE
--------
0. Dispositivos (seccion 02 y arriba en Mezcla): Onda detecta tus audifonos,
   bocinas, pantallas y microfonos. Toca uno y Windows pasa a sonar por el
   (salida y microfono cambian el predeterminado de Windows en los tres roles).
   En Mezcla, cada categoria tiene "Sale por": manda sus programas a otro
   dispositivo (p. ej. Discord a los audifonos y la musica a la bocina).
0b. Onda virtual (seccion 02): Onda funciona como dispositivo de audio, al estilo
   de SteelSeries Sonar. Los programas suenan por canales VIRTUALES; Onda escucha
   esos canales, los mezcla con su volumen general y el EQ (por software, sin
   Equalizer APO) y manda el resultado a los audifonos o bocina elegidos.
   Cambiar de audifonos a bocina es instantaneo y los programas no se enteran.
   Tambien puede procesar tu microfono (silencio + EQ) y entregarlo en un cable
   virtual, que Discord y los demas usan como microfono.
   DISPOSITIVO "ONDA": en la seccion 02, "Crear dispositivo Onda" deja en Windows
   un dispositivo llamado "Onda". Lo eliges como salida en Windows (Onda lo pone
   solo como predeterminado) y desde Onda eliges a que audifonos o bocina sale
   y que microfono usas. Como Windows no deja crear un dispositivo de audio sin
   un driver de kernel firmado, Onda descarga VB-CABLE de vb-audio.com (pide
   permiso de administrador una vez), lo instala y renombra sus puntas a "Onda"
   (salida) y "Onda - retorno" (lo que Onda escucha; no es un microfono). Si
   VB-CABLE ya estaba instalado, solo lo renombra, sin pedir administrador.
   Con un solo VB-CABLE no hay microfono virtual: Onda controla tu micro fisico
   (volumen, silencio, cual se usa). Para EQ en el micro hace falta un segundo
   cable (VB-CABLE A+B o Voicemeeter).
   Onda tambien puede usar los canales de un cable virtual ya instalado: VB-CABLE (gratis, vb-audio.com/Cable; A+B para mas
   canales), Voicemeeter o los canales de Sonar (con la app de Sonar cerrada,
   si no, el audio se oye doble). El volumen de cada canal en Windows funciona
   como su fader.
1. Mezclador por categorias (Discord, Juegos, Musica, Otros): volumen, silencio y
   medidor de nivel por categoria. Cada categoria agrupa programas por el nombre
   de su .exe (editable en la pestana Mezclador). Los programas que se abran
   despues heredan el volumen de su categoria. Los de "Otros" tienen botones
   rapidos "-> Discord", "-> Juegos", etc. para clasificarlos.
2. Microfono: volumen, silencio, medidor y atajo global para silenciar.
3. Ecualizador de 5 bandas (80 Hz, 250 Hz, 1 kHz, 4 kHz, 10 kHz) para el
   microfono y para la salida general. Con Onda virtual activo se aplica al
   instante dentro de Onda; sin el motor, usando Equalizer APO.
4. Clips tipo "momentos": un interruptor "Clips" (barra lateral, encabezado o
   pagina Clips) los activa o desactiva; Kyfa recuerda el estado al reabrirse.
   Mientras estan activos graba en segundo plano (GPU, en disco) y al pulsar el
   atajo guarda los ultimos 15 s - 2 min como .mp4 sin recodificar.
   - "Mis clips": galeria con miniaturas y duracion, reproductor dentro de
     Kyfa (pausa, barra de tiempo, volumen, Espacio = reproducir/pausar),
     mostrar en carpeta y enviar a la Papelera. "Cambiar carpeta" abre el
     selector de carpetas de Windows (no hace falta copiar la ruta).
   - Eliges la pantalla a grabar con una vista previa en vivo de cada monitor.
   - Pestana "Audio del clip": eliges que se graba.
     * Dispositivos de salida: marcas las salidas a grabar, cada una con su
       medidor en vivo. "Automatico" graba el predeterminado, o TODOS los
       canales de SteelSeries Sonar (Gaming, Chat, Media, Aux) si lo detecta.
     * Programas y categorias: activas apartados (categorias) y fijas cada
       programa en Auto / Si / No. Se graba aunque suene por otro dispositivo.
     * Microfono (eliges cual en la pestana Microfono).
   - El medidor "Audio que entra al clip" es exactamente lo que se oira; si hay
     sonido en una salida que no se graba, la app lo avisa y ofrece agregarla.
   - Si un dispositivo se desconecta o Sonar se reinicia, la captura se
     reintenta sola a los 2 s.

ATAJOS GLOBALES (funcionan dentro del juego; en Clips > Atajos haz clic en uno y
presiona la nueva combinacion)
   Ctrl+Shift+F10  guardar clip
   Ctrl+Shift+F9   iniciar/detener el buffer
   Ctrl+Shift+F11  silenciar/activar microfono

REQUISITOS (WINDOWS)
--------------------
- Windows 10 21H2 o superior / Windows 11 (la captura de audio por programa usa
  "process loopback" de WASAPI, disponible desde esa version).
- Rust (https://rustup.rs) y "Build Tools for Visual Studio" con la carga
  "Desarrollo para el escritorio con C++".
- ffmpeg 6.0 o mas nuevo (build "full" o "essentials" de gyan.dev). Copia ffmpeg.exe
  junto a onda.exe, o ponlo en el PATH, o indica su ruta en la pestana Clips.
- Para Onda virtual: un cable virtual (VB-CABLE, Voicemeeter o Sonar).
- Para el EQ sin el motor: Equalizer APO (https://sourceforge.net/projects/equalizerapo/).
  En su Configurator marca tu microfono (pestana Capture) y tus audifonos/bocinas
  (pestana Playback), y reinicia Windows una vez.
- Cualquier GPU moderna. Con el codificador "Automatico" el video no pasa por la
  CPU cuando la pantalla esta conectada a una GPU NVIDIA (NVENC) o Intel (Quick
  Sync). En laptops hibridas (pantalla en Intel, NVIDIA aparte) "Automatico" usa
  Quick Sync; forzar NVIDIA funciona pero copia cada cuadro por CPU.

COMPILAR
--------
    cargo build --release
    (el ejecutable queda en target\release\onda.exe)

Para probar en modo debug con consola:  cargo run
Diagnostico (debug): cargo run -- --selftest [--clip 8]
   lista pantallas, prueba la captura de audio y, con --clip, graba y guarda
   un clip de prueba en %TEMP%\onda-selftest.
   cargo run -- --selftest --devices [--beep]
   prueba el cambio de dispositivo (re-aplica el actual, no cambia nada) y el
   motor virtual; con --beep reproduce un tono en el canal y mide si sale.

COMPILAR EN LINUX
    Debian/Ubuntu:
      sudo apt install build-essential pkg-config libx11-dev libxcursor-dev \
        libxrandr-dev libxi-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev
    Luego:
      cargo build --release          (queda en target/release/kyfa)
      cargo deb                      (paquete .deb; requiere `cargo install cargo-deb`)

PRUEBAS
    cargo test        (en Windows y en Linux)

RAMAS Y RELEASES
    develop  -> rama de trabajo: todo se hace aqui (commits, PRs y releases).
                Cada push compila Windows y Linux (CI) y actualiza la
                release "Kyfa vX.Y.Z (develop)" con los descargables; es la
                que aparece como la ultima ("Latest") en GitHub.
    main     -> solo versiones muy estables; develop se fusiona en main
                cuando el dueno del proyecto lo aprueba.
    Para publicar una version (desde develop):
        git tag v0.3.0 && git push origin v0.3.0

PRIMER USO
----------
1. Abre Onda. Arriba en Mezcla elige por donde quieres escuchar y que micro usar. Abajo
   veras los programas que estan sonando.
2. Ajusta la lista de programas de cada categoria si hace falta (ej: agrega el
   .exe de tu juego a "Juegos").
3. Pestana Clips: haz clic en la pantalla que quieres grabar, elige duracion,
   FPS y calidad (el codificador "Automatico" elige NVENC/AMF/Quick Sync segun la
   GPU a la que esta conectada esa pantalla), pulsa "Iniciar buffer" y juega.
4. Pulsa Ctrl+Shift+F10 cuando pase algo. Se oye un beep al terminar de guardar.
   Los clips quedan en Videos\Onda (o en la carpeta que ya usabas).
5. Pestana Ecualizador: mueve las bandas y pulsa "Aplicar EQ".
   Si no tiene permisos para editar config.txt de Equalizer APO, el programa te
   muestra la linea "Include: ..." para pegarla una sola vez (como administrador).

CONSUMO DE RECURSOS
-------------------
- El video nunca pasa por la RAM de Onda: lo codifica ffmpeg en la GPU y los
  segmentos viven en un anillo en disco (carpeta %APPDATA%\Onda\buffer).
- Onda mantiene <0.5 s de audio por fuente; la interfaz se redibuja ~15
  veces por segundo (y nada si esta minimizada). Las vistas previas de pantalla
  solo se generan mientras la pestana Clips esta abierta.
- Mide el consumo real en el Administrador de tareas: la ventana (egui/OpenGL) es
  lo que mas pesa; ffmpeg es un proceso aparte.

SUSPENSION E HIBERNACION
------------------------
Al despertar el equipo, Kyfa lo detecta y recrea los flujos de audio (motor,
lista de dispositivos, volumenes) y reactiva los clips unos segundos despues.
Ademas el motor y la grabacion corrigen la deriva entre relojes de audio
(remuestreo de +-0.4 %), que antes se oia como chasquidos o audio roto, y si
un hilo de audio deja de responder se reemplaza solo.

LIMITES CONOCIDOS
-----------------
- El motor virtual agrega ~60 ms de latencia (colchon contra cortes), similar a
  Sonar. Si dos canales tienen relojes distintos, Onda descarta audio viejo en
  vez de acumular retraso (puede oirse un chasquido ocasional).
- "Sale por" usa la misma funcion interna de Windows que "Volumen de
  aplicaciones y preferencias de dispositivo"; Windows lo recuerda por programa.
- El EQ de Equalizer APO es por DISPOSITIVO, no por programa. Por eso el EQ cubre
  el microfono y la salida completa, no "solo Discord" o "solo el juego".
  EQ por programa requiere mandar cada categoria a un dispositivo virtual propio
  (por ejemplo VB-Cable) y es una ampliacion futura.
- El audio del clip es una sola pista mezclada (no pistas separadas por fuente).
- El clip dura entre N y N+1 segundos (segmentos de 1 s con keyframe exacto).
- "Programas y categorias" captura cada programa con process loopback
  (Windows 10 21H2+). Los enrutadores (Sonar, Voicemeeter) no se graban por
  programa salvo que los marques en "Si" (incluirian a todos).
- Con Sonar, no mezcles sus canales con tus audifonos fisicos en "Dispositivos":
  Sonar ya manda su mezcla a los audifonos y el audio se duplicaria.
- Si cambias el volumen de un programa en el mezclador de Windows, Onda solo
  lo vuelve a aplicar cuando cambias el control de su categoria o aparece una
  sesion nueva.
- Juegos en pantalla completa exclusiva pueden no capturarse con ddagrab: usa
  "pantalla completa sin bordes" (borderless).

ARCHIVOS
--------
  %APPDATA%\Onda\config.toml        configuracion
  %APPDATA%\Onda\onda_eq.txt        archivo que lee Equalizer APO
  %APPDATA%\Onda\buffer\ffmpeg.log  registro de ffmpeg (util si no graba)
