# 8. A carved pumpkin on the head; the resource pack replaces its blur with a grey haze.
execute as @a unless items entity @s armor.head * run item replace entity @s armor.head with minecraft:carved_pumpkin[custom_data={fog:1b}]
execute as @a if items entity @s armor.head *[!custom_data~{fog:1b}] run tellraw @s {"text":"[fog] you wear a helmet: take it off first","color":"red"}
execute as @a if items entity @s armor.head *[custom_data~{fog:1b}] run item replace entity @s armor.head with minecraft:carved_pumpkin[custom_data={fog:1b}]
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"pumpkin on the head","color":"white"}]
