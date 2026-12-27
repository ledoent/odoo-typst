// A paragraph may leave a single line on either page.
#set text(hyphenate: false, overhang: false, costs: (widow: 0%, orphan: 0%))
#set par(leading: 0pt, spacing: 0pt, first-line-indent: 0pt)
#set block(spacing: 0pt)
#set grid(inset: 0pt, stroke: none, align: top + left)
#let at(x, w, ..args) = {
  let body = block(width: w, ..args)
  if x == 0pt { body } else { pad(left: x, body) }
}
// A box that moves to the next page rather than break, unless it is higher than `room`, which
// is what a page has for it: Typst would let the rest run off the paper.
#let whole(room, x, w, ..args) = context {
  let fits = measure(block(width: w, ..args)).height <= room
  at(x, w, breakable: not fits, ..args)
}
// A box at least `h` high.
#let least(h, x, w, breakable: false, ..args) = context {
  if measure(block(width: w, ..args)).height < h {
    at(x, w, height: h, breakable: breakable, ..args)
  } else { at(x, w, ..args) }
}
// A box moved by a share of its own size.
#let shifted(w, x, y, body) = context {
  let h = measure(body).height
  move(dx: x.length + x.ratio * w, dy: y.length + y.ratio * h, body)
}
// A box with a soft shadow: a few faint ones on top of each other, `sizes` saying how far
// each sticks out. None for a box higher than a page.
#let shaded(room, x, w, dx, dy, radius, sizes, color, body) = context {
  let h = measure(body).height
  // `place` counts from the top of the box it is in, so the two get a box of their own.
  if h <= room {
    block({
      for e in sizes {
        place(top + left, dx: x + dx - e, dy: dy - e, rect(width: calc.max(0pt, w + 2 * e), height: calc.max(0pt, h + 2 * e), radius: calc.max(0pt, radius + e), fill: color))
      }
      body
    })
  } else { body }
}
// Whether a table row is higher than `room`: `cells` holds the padding, width and content.
#let tall(room, ..cells) = cells.pos().any(((around, w, body)) => around + measure(block(width: w, body)).height > room)
#let strut(top, bottom) = box(width: 0pt, height: top + bottom, baseline: bottom)
// The same for what is in a table cell, which draws its own box.
#let minh(h, breakable: false, body) = context {
  if measure(body).height < h { block(height: h, breakable: breakable, body) } else { body }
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
// the floats and wide once past them. `items` holds (gap, narrow, wide), with `false` instead of
// `narrow` for one that has to go below the floats.
#let beside(widths, left, right, items) = context {
  let height = calc.max(measure(left).height, measure(right).height)
  let (y, n) = (0pt, 0)
  while n < items.len() and items.at(n).at(1) != false and y + items.at(n).at(0) < height {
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
