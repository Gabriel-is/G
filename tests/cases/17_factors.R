library(dplyr)
library(readr)
library(forcats)
birds <- read_csv("tests/data/birds.csv", show_col_types = FALSE)
sizes <- c("small", "medium", "large")
result <- birds |>
  mutate(
    size = factor(case_when(mass_g < 3500 ~ "small", mass_g < 5000 ~ "medium", .default = "large"), levels = sizes),
    sp = factor(species),
    sp_rev = fct_rev(sp),
    isl = fct_relevel(factor(island), "Torgersen"),
    size_code = as.integer(size),
    is_big = size == "large",
    in_set = sp %in% c("Adelie", "Gentoo")
  ) |>
  arrange(size, desc(sp_rev), isl, id) |>
  select(id, size, sp, sp_rev, isl, size_code, is_big, in_set)
