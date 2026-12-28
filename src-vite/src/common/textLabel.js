// Leaflet parses string tooltip content as HTML. Names that come from files must
// be passed as a node so they are only ever shown as text.
export function textLabel(text, doc = document) {
  const node = doc.createElement('span')
  node.textContent = String(text)
  return node
}
