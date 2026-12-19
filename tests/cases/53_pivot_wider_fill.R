library(dplyr)
library(readr)
library(tidyr)
scores <- read_csv("tests/data/scores.csv", show_col_types = FALSE)
long <- scores |>
  pivot_longer(-c(student, term), names_to = "subject", values_to = "score", values_drop_na = TRUE)
result <- long |>
  pivot_wider(names_from = term, values_from = score, values_fill = 0)
