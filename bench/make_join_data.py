#!/usr/bin/env python3
"""Generate bench/facts.csv (2M rows) and bench/dims.csv (100k rows) for
bench/join.R. Seeded, so every machine benchmarks the same data."""
import random
random.seed(2)
N_DIM = 100_000
with open("bench/dims.csv", "w") as f:
    f.write("key,grp,w\n")
    for k in range(1, N_DIM + 1):
        f.write(f"{k},g{random.randint(1, 50)},{random.random():.6f}\n")
with open("bench/facts.csv", "w") as f:
    f.write("id,key,v\n")
    for i in range(1, 2_000_001):
        # ~5% of keys miss the dimension table, so the left join keeps NAs
        k = random.randint(1, int(N_DIM * 1.05))
        f.write(f"{i},{k},{random.random() * 100:.4f}\n")
