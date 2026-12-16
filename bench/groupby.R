library(dplyr)
library(readr)
d <- read_csv("bench/big.csv", show_col_types = FALSE)
result <- d |>
  filter(v2 > 10) |>
  group_by(id1, id2) |>
  summarise(n = n(), s = sum(v1), m = mean(v2), .groups = "drop") |>
  arrange(desc(s), id1, id2)
write_csv(result, "bench/out.csv")
