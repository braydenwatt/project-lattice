export const photos = [
  { file: 'gate', title: 'Red gate', description: 'A red Minecraft gate framing a colorful city build' },
  { file: 'workshop', title: 'Across the workshop', description: 'An industrial build viewed down a glass-lined walkway' },
  { file: 'portal', title: 'Portal room', description: 'Players meeting around an End portal' },
  { file: 'stronghold', title: 'In the stronghold', description: 'A closer view of the group at the End portal' },
  { file: 'portrait', title: 'At the entrance', description: 'An armored player in front of a brick entrance' },
  { file: 'rooftop', title: 'Copper rooftops', description: 'Players on a copper and timber rooftop' },
] as const

export const artwork = (file: string) => `/art/${file}.png`
