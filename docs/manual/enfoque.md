# Modo Enfoque

El modo Enfoque te devuelve el control de tu bandeja de entrada. Está inspirado en Hey: el correo no entra sin más, primero decides quién puede escribirte.

## Por aprobar: quién puede escribirte

La primera vez que alguien te escribe, su correo no va a tu bandeja: espera en **Por aprobar**. Para cada remitente decides:

- **Sí**, y a dónde va su correo: **Principal**, **Novedades** o **Recibos**.
- **No**: no volverás a ver su correo en tus bandejas. Lo encontrarás en **Rechazados** por si cambias de idea.

Tus contactos, y las personas a las que escribes, se aprueban solos. El correo que ya tenías antes de conectar la cuenta tampoco pasa por aquí.

![Remitentes por aprobar](/img/es/por-aprobar.png)

### Reglas y lista de remitentes

En **Ajustes › Remitentes** puedes:

- **Crear reglas** que aprueban o rechazan de antemano a quien te escriba por primera vez. Cada regla compara la dirección del remitente de una de estas formas:
  - **Dirección:** una dirección exacta, como `ana@ejemplo.es`.
  - **Dominio:** todo un dominio y sus subdominios, como `ejemplo.es` (vale también para `mail.ejemplo.es`).
  - **Comodín:** la dirección entera con `*` (cualquier cosa) y `?` (un carácter), como `*@*.tienda.es` o `boletin*@*`.
  - **Regex:** una expresión regular, sin distinguir mayúsculas, como `^(info|ventas)@.+\.com$`. Usa `^` y `$` para anclarla.

  Al aprobar, eliges a dónde va su correo o lo dejas en **Automático** para que Buzón lo deduzca de cada mensaje. Una regla nueva decide también sobre quien ya esté esperando en **Por aprobar**. Si varias coinciden, manda la más concreta (dirección, dominio, comodín y regex, en ese orden) y, a igualdad, rechazar. Las reglas mandan incluso sobre tus contactos, pero no cambian lo que ya decidiste sobre alguien.
- **Ver a los aprobados y los rechazados**, buscarlos, cambiar a dónde va su correo, rechazar a quien aprobaste o aprobar a quien rechazaste.
- **Olvidar** a un remitente: su próximo correo vuelve a pasar por el filtro (y por las reglas).

::: tip Expresiones seguras
Las regex se comprueban al guardarlas y se ejecutan en tiempo lineal: no admiten referencias hacia atrás (`\1`) ni lookaround (`(?=…)`), y se rechazan las demasiado complejas o las que valen para cualquier dirección (como `.*`).
:::

## Principal, Novedades y Recibos

- **Principal:** las personas y lo que de verdad importa.
- **Novedades:** boletines, promociones y notificaciones. Se leen de un vistazo, cuando te viene bien.
- **Recibos:** facturas, pedidos, envíos y tickets.

Puedes cambiar a dónde va el correo de un remitente en cualquier momento desde la cabecera de su conversación.

## Las pilas

Para lo que no puedes resolver ahora:

- **Responder luego** (<kbd>l</kbd>): conversaciones que tienes que contestar. Cuando respondes, salen solas de la pila. **Responder en bloque** abre una tras otra para que las despaches del tirón.
- **Apartados** (<kbd>p</kbd>): lo que quieres tener a mano (una reserva, un número de pedido…).
- **Pospuestos** (<kbd>b</kbd>, hasta mañana): desaparecen y **reaparecen** arriba de Principal el día y la hora que elijas.

## Notas privadas

En cualquier conversación puedes escribir una **nota** que solo ves tú: «llamar el martes», «presupuesto aprobado»…

## Píxeles espía

Buzón quita las imágenes invisibles que usan algunos remitentes para saber si abres sus correos, y te dice de quién eran.
