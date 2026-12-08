# 1. Blindness: black fog ~5 blocks away. The amplifier is not read by the client's fog code.
effect give @a minecraft:blindness infinite 0 true
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"blindness on (amplifier 0)","color":"white"}]
