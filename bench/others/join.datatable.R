library(data.table)
facts <- fread("bench/facts.csv")
dims <- fread("bench/dims.csv")
j <- dims[facts, on = "key"]  # left join: every fact row, dims columns NA on a miss
r <- j[!is.na(grp), .(n = .N, total = sum(v * w)), by = grp]
setorder(r, grp)
fwrite(r, "bench/out.csv")
