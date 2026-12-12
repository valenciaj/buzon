# Asistente (Jev)

Buzón puede ayudarse de **Jev**, el modelo de decisiones de [TypeSafe AI](https://typesafe.ai). Jev no escribe textos: elige entre opciones y dice con qué seguridad. Buzón lo usa para tres cosas:

- **«Por aprobar»**: junto a cada remitente nuevo verás una sugerencia, por ejemplo *aprobar, a Novedades (92 %)*. Pulsa **Aplicar** para hacerle caso o decide tú con los botones de siempre.
- **Reglas sugeridas**: en **Ajustes › Remitentes** aparecen reglas que salen de lo que ya has decidido. Por ejemplo, si has rechazado a tres remitentes de `ofertas.example`, te propone rechazar todo ese dominio. **Crear regla** la guarda; **Descartar** hace que no vuelva a salir. Nunca propone dominios de correo de todo el mundo, como `gmail.com`.
- **Etiquetas**: si tienes etiquetas, al llegar correo nuevo te sugiere cuál le va. La verás encima del mensaje, con **Ponerla** y **Descartar**.

## Activarlo

Está apagado. Si el administrador lo ha configurado, en **Ajustes › Apariencia** verás **Asistente (Jev)** con tres modos:

| Modo | Qué hace |
|---|---|
| Apagado | No se envía nada a Jev. |
| Solo sugerencias | Sugiere; decides tú con un toque. |
| Etiquetar solo | Además, pone la etiqueta él solo cuando está muy seguro. |

A quién aprobar o rechazar lo decides siempre tú: el asistente nunca lo hace solo.

## Qué se envía

Solo el **remitente** (nombre y dirección) y el **asunto**. Nunca el contenido del correo, los destinatarios ni los adjuntos. Para las reglas sugeridas, como mucho los nombres de dominio.

## Tus reglas mandan

- Quien cumple una de tus reglas de remitentes no llega a «Por aprobar», así que el asistente ni lo ve.
- Si uno de tus filtros etiqueta un mensaje, el asistente no propone otra etiqueta.
- Si Jev tarda o falla, Buzón sigue igual, sin sugerencias.
