// A paragraph may leave a single line on either page.
#set text(hyphenate: false, overhang: false, costs: (widow: 0%, orphan: 0%))
#set par(leading: 0pt, spacing: 0pt, first-line-indent: 0pt)
#set block(spacing: 0pt)
#set grid(inset: 0pt, stroke: none, align: top + left)
#let at(x, w, ..args) = pad(left: x, block(width: w, ..args))
// A box that moves to the next page rather than break, unless it is higher than a page:
// Typst would let the rest run off the paper.
#let whole(x, w, ..args) = layout(size => {
  let fits = measure(block(width: w, ..args)).height <= size.height
  pad(left: x, block(width: w, breakable: not fits, ..args))
})
// A box moved by a share of its own size.
#let shifted(w, x, y, body) = context {
  let h = measure(body).height
  move(dx: x.length + x.ratio * w, dy: y.length + y.ratio * h, body)
}
// A box with a soft shadow: a few faint ones on top of each other, `sizes` saying how far
// each sticks out. None for a box higher than a page.
#let shaded(limit, x, w, dx, dy, radius, sizes, color, body) = context {
  let h = measure(body).height
  // `place` counts from the top of the box it is in, so the two get a box of their own.
  if h <= limit {
    block({
      for e in sizes {
        place(top + left, dx: x + dx - e, dy: dy - e, rect(width: calc.max(0pt, w + 2 * e), height: calc.max(0pt, h + 2 * e), radius: calc.max(0pt, radius + e), fill: color))
      }
      body
    })
  } else { body }
}
#let tall(limit, w, body) = measure(block(width: w, body)).height > limit
#let strut(top, bottom) = box(width: 0pt, height: top + bottom, baseline: bottom)
// A box at least `h` high.
#let minh(h, body) = context {
  let need = measure(body).height
  if need < h { block(height: h, breakable: false, body) } else { body }
}
// Content in a box of fixed height, which it may run out of. Typst would lay it out
// in the height there is, and stack what does not fit on one spot.
#let over(w, body) = place(top + left, block(width: w, height: 100000pt, body))
// A box whose bottom edge is `y` below the top of the box it is in.
#let hang(x, y, body) = place(top + left, dx: x, dy: y - 100000pt, block(height: 100000pt, align(bottom, body)))
// A table that is to be `h` high: `rows` says which rows take what is left.
#let stretch(h, rows, make) = context {
  let plain = make(auto)
  if measure(plain).height >= h { plain } else { block(height: h, breakable: false, make(rows)) }
}
// An inline-block hung from the top of its line, or with its middle `up` above the
// baseline. Its margins may be negative, and then it takes less room than it covers.
#let hung(w, above, below, top: none, up: 0pt, body) = context {
  let h = calc.max(0pt, measure(block(width: w, body)).height + above + below)
  let shift = if top != none { h - top } else { h / 2 - up }
  box(width: w, height: h, baseline: (at: bottom, shift: shift), place(std.top + left, dy: above, block(width: w, height: 100000pt, body)))
}
// An inline-block with a height of its own. The line goes by its text, which is where
// it would be in a box as high as the text, `plain`, `below` being its distance there.
#let sized(w, below, plain, body) = context {
  let more = measure(body).height - measure(plain).height
  box(width: w, baseline: (at: bottom, shift: below + more), align(left, body))
}
// An inline-block alone on its line, `depth` being its last baseline's distance
// from the bottom: the line is never lower than the text around it would be.
#let alone(top, depth, below, body) = context {
  let above = measure(body).height - depth
  if above < top { v(top - above) }
  body
  if below > 0pt { v(below) }
}
// Floats, and the blocks after them: each block is narrow while it starts beside
// the floats and wide once past them. `items` holds (gap, narrow, wide).
#let beside(widths, left, right, items) = context {
  let height = calc.max(measure(left).height, measure(right).height)
  let (y, n) = (0pt, 0)
  while n < items.len() and y + items.at(n).at(0) < height {
    y += items.at(n).at(0) + measure(items.at(n).at(1)).height
    n += 1
  }
  grid(columns: widths, left, for (gap, narrow, _) in items.slice(0, n) { v(gap); narrow }, right)
  let height = calc.max(height, y)
  for (i, (gap, _, wide)) in items.slice(n).enumerate() {
    if i == 0 { v(calc.max(0pt, y + gap - height)) } else { v(gap) }
    wide
  }
}
