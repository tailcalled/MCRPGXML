# 9. Freezing (new in 26.4): adds frozen ticks, so the powder-snow frost overlay grows
# at the screen's rim. Once fully frozen (7 s) it hurts, like powder snow.
effect give @a minecraft:freezing infinite 0 true
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"freezing on (it hurts once fully frozen; see freezing_safe)","color":"white"}]
