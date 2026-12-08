# Puts veil $(n) on each player's head, unless the head holds something that is not ours.
$execute as @a unless items entity @s armor.head *[!custom_data~{fog:1b}] run item replace entity @s armor.head with minecraft:paper[equippable={slot:"head",camera_overlay:"fog:misc/veil_$(n)"},item_model="fog:nothing",item_name="Fog veil",custom_data={fog:1b}]
execute as @a if items entity @s armor.head *[!custom_data~{fog:1b}] run tellraw @s {"text":"[fog] you wear a helmet: take it off first, or try veil_offhand","color":"red"}
$tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"veil $(n) on the head","color":"white"}]
