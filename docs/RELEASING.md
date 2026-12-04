# Publicar Telar para macOS

El release incluye dos DMG: Apple Silicon (`arm64`) e Intel (`x86_64`), para macOS 15 o posterior. Cada DMG contiene `Telar.app` y un acceso a **Aplicaciones**. El usuario abre el DMG, arrastra Telar a **Aplicaciones**, expulsa el disco y abre Telar desde Finder o Spotlight. La fórmula que compila desde código fuente instala el comando `telar`; no instala `Telar.app` en Aplicaciones.

## Configuración única

1. Inscríbete en el [Apple Developer Program](https://developer.apple.com/programs/enroll/). En [Certificates, Identifiers & Profiles](https://developer.apple.com/account/resources/certificates/list), crea un certificado **Developer ID Application** para el equipo que publica Telar. No uses **Apple Development**, **Mac App Distribution** ni **Developer ID Installer**.
2. En el Mac donde generaste la solicitud del certificado (CSR), instala el certificado en **Acceso a Llaveros**. Exporta el certificado **junto con su clave privada** como `.p12`, con contraseña. Ejecuta `security find-identity -v -p codesigning` para obtener el nombre completo de la identidad.
3. En tu [cuenta Apple](https://account.apple.com/), habilita la autenticación de dos factores y genera una [contraseña específica para apps](https://support.apple.com/102654) para el servicio de notarización. Obtén el **Team ID** en [Membership Details](https://developer.apple.com/account#MembershipDetails). La cuenta Apple debe tener acceso a ese equipo y este debe tener vigentes los acuerdos de Apple.
4. En GitHub abre **Settings → Secrets and variables → Actions → Repository secrets** de `neux-ai-lab/telar` y configura:

   | Secret | Valor |
   | --- | --- |
   | `MACOS_CERTIFICATE` | Salida de `base64 -i DeveloperID.p12 | tr -d '\n'` ejecutado en tu Mac. |
   | `MACOS_CERTIFICATE_PASSWORD` | Contraseña con la que exportaste el `.p12`. |
   | `MACOS_SIGN_IDENTITY` | Nombre completo: `Developer ID Application: Nombre de la organización (TEAMID)`. |
   | `APPLE_ID` | Correo de la cuenta Apple que usará el notario. |
   | `APPLE_TEAM_ID` | Identificador del equipo incluido en la identidad de firma. |
   | `APPLE_APP_PASSWORD` | Contraseña específica para apps; no la contraseña de inicio de sesión. |

   Base64 **no cifra** la clave. Guarda estos valores solo en los secretos de GitHub (no en Git, issues ni logs) y restringe quién puede crear tags `v*`. El workflow importa el certificado en un llavero temporal que elimina al terminar. Rota credenciales si se exponen.

## Crear un release

1. Integra el workflow en `main` y confirma que estás etiquetando un commit revisado. Envía un tag nuevo:

   ```sh
   git switch main
   git pull --ff-only
   git tag -a v0.1.0 -m "Telar 0.1.0"
   git push origin v0.1.0
   ```

   Para una candidata usa, por ejemplo, `v0.1.0-rc.1`. El workflow la marca como *pre-release* y no genera el cask.
2. En **Actions → macOS release**, espera a que terminen ambas arquitecturas. El workflow firma `telar-hook`, Carapace y la app con **Developer ID Application** y **Hardened Runtime**; Apple notariza la app y el DMG, y el workflow adjunta y valida ambos tickets. Si falta un secreto o falla la firma, la notarización o la verificación, no se prepara el borrador con esos archivos.
3. El workflow crea un **borrador** en GitHub Releases con ambos DMG y `SHA256SUMS.txt`. Las versiones estables incluyen también `telar.rb`. Revisa los archivos, prueba la instalación en un Mac limpio en cada arquitectura y luego pulsa **Publish release**. No publiques mientras el workflow siga ejecutándose. Un release público no se sobreescribe: para corregirlo, usa otro tag.

Para un ensayo sin secretos, usa **Run workflow**. Los DMG de ese run son artefactos de CI firmados *ad hoc*, **no notarizados**, y no se adjuntan a un release.

## Habilitar Homebrew

El cask instala el mismo `Telar.app` del DMG en **Aplicaciones**; no compila el proyecto. Tras publicar el primer release estable:

1. Crea el repositorio público `null-ai-lab/homebrew-tap` si todavía no existe.
2. Descarga `telar.rb` del release y súbelo como `Casks/telar.rb` al branch por defecto del tap. El fichero ya tiene los SHA-256 de los dos DMG finales. Repite este paso al publicar una nueva versión estable. El workflow de Telar no escribe en el otro repositorio.
3. Prueba:

   ```sh
   brew install --cask null-ai-lab/tap/telar
   open -a Telar
   ```

Si ya habías instalado hooks de agentes desde una compilación local o desde la fórmula, vuelve a configurarlos desde **Agents → Install Hooks** en la app instalada. Algunas integraciones guardan la ruta absoluta de `telar-hook`.

## Verificar Gatekeeper

En un Mac de prueba, descarga el DMG desde GitHub como lo haría un usuario, valida la suma, arrastra la app a Aplicaciones y ábrela desde Finder. Para diagnosticar:

```sh
shasum -a 256 -c SHA256SUMS.txt       # con ambos DMG en el directorio
xcrun stapler validate Telar-v0.1.0-macos-arm64.dmg
xcrun stapler validate /Applications/Telar.app
codesign --verify --strict --deep --verbose=2 /Applications/Telar.app
syspolicy_check distribution /Applications/Telar.app
```

No desactives Gatekeeper ni elimines la cuarentena para probar. macOS puede pedir la confirmación normal de primera apertura de una app descargada. Firma y notarización permiten a macOS verificar el origen, la integridad y la revisión de Apple, pero no garantizan que ningún antivirus genere un falso positivo. Si Apple rechaza el envío, revisa el informe de `notarytool` en Actions y [las causas habituales](https://developer.apple.com/documentation/security/resolving-common-notarization-issues). Si un antivirus bloquea un DMG correctamente firmado, investiga el binario exacto, su SHA-256 y el motivo antes de distribuirlo o reportarlo al proveedor.

Referencias: [Apple Developer ID](https://developer.apple.com/developer-id/), [notarización de Apple](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution), [Homebrew Cask Cookbook](https://docs.brew.sh/Cask-Cookbook).
