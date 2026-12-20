import polars as pl
(pl.scan_csv("bench/big.csv")
   .filter(pl.col("v2") > 10)
   .group_by(["id1", "id2"])
   .agg(n=pl.len(), s=pl.col("v1").sum(), m=pl.col("v2").mean())
   .sort(["s", "id1", "id2"], descending=[True, False, False])
   .collect()
   .write_csv("bench/out.csv"))
