library(dplyr)
library(readr)
birds <- read_csv("tests/data/birds.csv", show_col_types = FALSE)
result <- birds |>
  filter(id <= 60) |>
  mutate(
    half = round(id / 2 + 0.5 * (id %% 2)),
    neg_mod = (-id) %% 7,
    int_div = id %/% 7,
    na_if = ifelse(bill_mm > 45, "long", "short"),
    na_case = case_when(bill_mm > 50 ~ "huge", bill_mm > 40 ~ "big", .default = "other"),
    sex_na = is.na(sex),
    lagged = lag(mass_g),
    running = cumsum(year - 2000)
  ) |>
  arrange(desc(bill_mm), sex, id)
