#!/usr/bin/env python3
"""Generate bench/big.csv (3M rows, ~60 MB) for bench/groupby.R."""
import random
random.seed(1)
with open("bench/big.csv", "w") as f:
    f.write("id1,id2,v1,v2\n")
    for _ in range(3_000_000):
        f.write(f"id{random.randint(1,100)},k{random.randint(1,1000)},{random.randint(1,5)},{random.random()*100:.4f}\n")
