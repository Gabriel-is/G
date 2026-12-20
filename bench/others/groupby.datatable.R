library(data.table)
d <- fread("bench/big.csv")
r <- d[v2 > 10, .(n = .N, s = sum(v1), m = mean(v2)), by = .(id1, id2)]
setorder(r, -s, id1, id2)
fwrite(r, "bench/out.csv")
