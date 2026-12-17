library(dplyr)
library(readr)
facts <- read_csv("bench/facts.csv", show_col_types = FALSE)
dims <- read_csv("bench/dims.csv", show_col_types = FALSE)
result <- facts |>
  left_join(dims, by = "key") |>
  filter(!is.na(grp)) |>
  group_by(grp) |>
  summarise(n = n(), total = sum(v * w), .groups = "drop") |>
  arrange(grp)
write_csv(result, "bench/out.csv")
