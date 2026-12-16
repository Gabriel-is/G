library(dplyr)
library(readr)
birds <- read_csv("tests/data/birds.csv", show_col_types = FALSE)
cutoff <- 2008
result <- birds |>
  filter(year >= cutoff, !is.na(sex)) |>
  group_by(island) |>
  filter(bill_mm > median(bill_mm, na.rm = TRUE)) |>
  ungroup() |>
  mutate(bill_r = round(bill_mm), ratio = round(mass_g / bill_mm, 2)) |>
  select(id, island, starts_with("bill"), ratio) |>
  arrange(island, desc(ratio), id)
