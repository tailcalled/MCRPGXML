# 9b. Freezing plus Resistance V, which stops the freeze damage.
effect give @a minecraft:freezing infinite 0 true
effect give @a minecraft:resistance infinite 4 true
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"freezing on, with resistance","color":"white"}]
