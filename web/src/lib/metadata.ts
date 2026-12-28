export const validName = (name: string) =>
  name.length > 0 && !/[\p{Cc}\\/]/u.test(name) && new TextEncoder().encode(name).length <= 1024

export const validTags = (tags: string[]) =>
  tags.length <= 32 &&
  tags.every((tag) => tag.length > 0 && tag.trim() === tag && Array.from(tag).length <= 80 && !/\p{Cc}/u.test(tag))

export const parseTags = (value: string) => [
  ...new Set(
    value
      .split(/[,，]/)
      .map((tag) => tag.trim())
      .filter(Boolean),
  ),
]
