# 1b. Blindness with amplifier 4, to compare with amplifier 0 (expected: the same).
effect give @a minecraft:blindness infinite 4 true
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"blindness on (amplifier 4)","color":"white"}]
