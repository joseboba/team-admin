# Roadmap Fintech: transcripción de las imágenes

Fuente: dos capturas del 2026-12-17 (septiembre a diciembre 2026 y enero a abril 2027). Las imágenes no quedaron guardadas en esta carpeta: los archivos temporales ya no existían al copiarlos. Guardar los originales en `roadmap/`.

Las fechas son **aproximadas**: se leyeron midiendo las barras contra las líneas de mes. Margen de error de unos 3 días. Ninguna es fecha oficial hasta que el TL la confirme.

Etapas de cada barra: PS/Refinamiento, Desarrollo, QA.

## Enero a abril 2027

### Producto Claro

| Épica | Código | Inicio | Fin desarrollo | Fin QA | Avance |
|---|---|---|---|---|---|
| [PEPSICHAT] Activación Tiempo de aire en Pepsi Chat | F2026-250 | viene de 2026 | ~16-ene | ~20-ene | No iniciado (tramo de enero) |
| [PEPSICHAT] Venta paquetes y recargas | F2026-298 | viene de 2026 | ~16-ene | ~20-ene | No iniciado (tramo de enero) |
| [SAP] Creación de nuevo producto en SAP | F2026-299 | viene de 2026 | ~31-ene | sin tramo de QA | No iniciado (tramo de enero) |
| [ENTREGA] Cobro y conciliación | F2026-289 | ~01-feb | ~01-mar | ~11-mar | No iniciado |
| Desarrollo de servicios CLARO (barra punteada: lo hace Claro) | sin código | ~01-ene | ~01-mar | no aplica | Dependencia externa |
| Integración a servicios CLARO | sin código | ~01-mar | no aplica | ~31-mar | No iniciado, barra solo de QA |
| Correcciones y soporte inmediato a Piloto Huehuetenango | sin código | ~01-mar | no aplica | ~29-abr | No iniciado, barra solo de QA |

En F2026-299, el refinamiento llega hasta ~11-ene y el desarrollo ocupa el resto del mes.

Línea roja vertical en ~01-mar: coincide con la entrega de los servicios de Claro y el inicio del piloto.

### Producto de Pago

| Épica | Código | Inicio | Fin desarrollo | Fin QA | Avance |
|---|---|---|---|---|---|
| [Delivery] Implementar pagos mixtos Perú | sin código | ~11-mar | ~10-abr | ~18-abr | No iniciado |
| [Delivery] Pago con envase | sin código | ~22-mar | ~21-abr | ~30-abr | Barra amarilla (resaltada) |

## Septiembre a diciembre 2026

### CLARO: Venta de productos

| Épica | Código | Inicio | Fin desarrollo | Fin QA | Avance |
|---|---|---|---|---|---|
| [CLARO] Activación Tiempo de aire en Pepsi Chat | F2026-250 | ~14-oct | ~14-dic | sigue en 2027 | En proceso |
| [CLARO] Venta de recargas y paquetes en Pepsi Chat | F2026-298 | ~01-dic | ~25-dic | sigue en 2027 | En proceso |
| [CLARO] Creación de nuevo producto en SAP | F2026-299 | ~01-nov | sigue en 2027 | sin tramo de QA | En proceso |

En F2026-299, el refinamiento llega hasta ~21-nov.

### YAYO: Flujo de on-boarding digital

| Épica | Código | Inicio | Fin desarrollo | Fin QA | Avance |
|---|---|---|---|---|---|
| [YAYO] Tracking de Landing GT y SV | sin código | ~01-sep | ~23-sep | ~30-sep | Completado |

### Servicio

| Épica | Código | Inicio | Fin desarrollo | Fin QA | Avance |
|---|---|---|---|---|---|
| [Delivery] PERÚ Pago con YAPE BCP | F2026-?18 (un dígito tapado por el cursor) | ~01-sep | ~18-oct | ~31-oct | Completado |

### Expansión

| Épica | Inicio | Fin | Avance |
|---|---|---|---|
| YAPE Perú | ~01-nov | ~30-dic | Completado |
| Pago con tarjeta en Pepsi chat GT | ~22-nov | ~30-dic | Completado |
| Despliegue yayo SLV | ~12-sep | ~30-dic | Completado |

## Lecturas

1. **Tres épicas cierran en enero**: F2026-250 y F2026-298 terminan desarrollo ~16-ene y QA ~20-ene; F2026-299 termina desarrollo ~31-ene.
2. **Dos ya se movieron**: en la imagen de 2026, F2026-250 terminaba desarrollo ~14-dic y F2026-298 ~25-dic. En la de 2027 ambas pasan a ~16-ene. Son los primeros registros para el historial de cambios de fecha.
3. **La fecha del equipo de desarrollo es el fin de desarrollo, no el fin de la barra.** El tramo de QA va después.
4. **Dependencia externa**: "Integración a servicios CLARO" y el piloto de Huehuetenango dependen de que Claro entregue sus servicios ~01-mar.
5. **Marzo y abril se solapan**: integración Claro, soporte al piloto, pagos mixtos Perú y pago con envase corren al mismo tiempo con 3 desarrolladores.

## Por confirmar

- Dígito tapado en el código de "PERÚ Pago con YAPE BCP".
- Qué significa la barra amarilla de "Pago con envase" (¿en proceso o resaltada?).
- Qué marca la línea roja de ~01-mar.
- Fechas exactas de enero: no hay; solo las aproximadas de arriba.
