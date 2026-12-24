library(dplyr)
library(readr)
library(stringr)
people <- read_csv("tests/data/text.csv", show_col_types = FALSE)
result <- people |>
  mutate(
    clean = str_trim(name),
    upper = str_to_upper(clean),
    lower = str_to_lower(clean),
    n_chars = str_length(clean),
    has_fox = str_detect(note, "fox"),
    starts_b = str_starts(str_to_lower(note), "b"),
    ends_e = str_ends(note, "e"),
    domain = str_extract(email, "@[a-z.]+"),
    user = str_replace(email, "@.*$", ""),
    squished = str_squish(note),
    dashes = str_replace_all(note, " ", "-"),
    first3 = str_sub(clean, 1, 3),
    last2 = str_sub(clean, -2, -1),
    code_num = as.numeric(str_sub(code, 3, 5)),
    padded = str_pad(as.character(id), 4, pad = "0"),
    tag = str_c(code, "/", id),
    vowels = str_count(str_to_lower(clean), "[aeiou]")
  ) |>
  filter(!str_detect(coalesce(email, ""), "uni")) |>
  select(-name, -note)
