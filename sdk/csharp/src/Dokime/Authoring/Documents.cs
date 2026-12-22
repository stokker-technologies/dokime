/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using System.Text.RegularExpressions;

namespace Dokime.Documents;

// Each Value Is Composed With Object Initializers And Converts Into Its Canonical Message, Copying Its Operands.

/// <summary>A Card a Section Holds.</summary>
public abstract record Card
{
  /// <summary>The Columns the Card Spans: Of Twelve in a Section, or of Its Layout's Widths.</summary>
  public uint? Columns
  {
    get; init;
  }
  /// <summary>The Rows the Card Spans in Its Section or Layout.</summary>
  public uint? Rows
  {
    get; init;
  }

  /// <summary>Writes the Card's Content.</summary>
  private protected abstract global::Dokime.Card Body();
  internal global::Dokime.Card ToMessage()
  {
    var card = Body();
    if (Columns is not null || Rows is not null)
      card.Layout = new CardLayout { Columns = Columns ?? 0, Rows = Rows ?? 0 };
    return card;
  }
}

/// <summary>One Plotted Value: Its Own Y, Optional Z and Colour, Drawn Against the Plot's Axes.</summary>
public sealed record Trace(Expression? Y = null)
{
  public Expression? Z
  {
    get; init;
  }
  public Expression? Color
  {
    get; init;
  }
  public ColorScale ColorScale { get; init; } = ColorScale.Thermal;
  public TraceAxis Axis { get; init; } = TraceAxis.Left;

  public static implicit operator Trace(Expression y) => new(y);

  internal global::Dokime.Trace ToMessage() => new()
  {
    Y = Y?.Message.Clone(),
    Z = Z?.Message.Clone(),
    Color = Color?.Message.Clone(),
    ColorScale = Color is null ? ColorScale.Unspecified : ColorScale,
    Axis = Axis,
  };
}

/// <summary>One Row or Column of a Grid Chart: Its Key, Label, Order and Optional Group.</summary>
public sealed record GridAxisEntry(string Key, string Label = "")
{
  public int Order
  {
    get; init;
  }
  public string? Group
  {
    get; init;
  }

  internal global::Dokime.GridAxisEntry ToMessage()
  {
    var entry = new global::Dokime.GridAxisEntry { Key = Key, Label = Label, Order = Order };
    if (Group is not null)
      entry.Group = Group;
    return entry;
  }
}

/// <summary>Marks the Grid Cell Where Row and Column Meet.</summary>
public sealed record GridHighlight(Expression Row, Expression Column, string Label = "")
{
  internal global::Dokime.GridHighlight ToMessage() => new() { Row = Row.Message.Clone(), Column = Column.Message.Clone(), Label = Label };
}

/// <summary>A Horizontal Line at a Constant or an Expression's Value.</summary>
public sealed record ReferenceLine(Expression Value)
{
  public string Label { get; init; } = "";
  public string Color { get; init; } = "";
  internal global::Dokime.ReferenceLine ToMessage() => new() { Value = Value.Message.Clone(), Label = Label, Color = Color };
}

/// <summary>A Shaded Range Between Min and Max, or Around a Center Within a Tolerance.</summary>
public sealed record ReferenceBand
{
  public Expression? Min
  {
    get; init;
  }
  public Expression? Max
  {
    get; init;
  }
  public Expression? Center
  {
    get; init;
  }
  public Expression? Tolerance
  {
    get; init;
  }
  public string Label { get; init; } = "";
  public string Color { get; init; } = "";

  internal global::Dokime.ReferenceBand ToMessage() => new()
  {
    Min = Min?.Message.Clone(),
    Max = Max?.Message.Clone(),
    Center = Center?.Message.Clone(),
    Tolerance = Tolerance?.Message.Clone(),
    Label = Label,
    Color = Color,
  };
}

/// <summary>A Grid Chart's Row, Column and Frame Bindings With Their Entries and Highlights.</summary>
public sealed record Grid(Expression Row, Expression Column, Expression Frame)
{
  public IReadOnlyList<GridAxisEntry> Rows { get; init; } = [];
  public IReadOnlyList<GridAxisEntry> Columns { get; init; } = [];
  public IReadOnlyList<GridHighlight> Highlights { get; init; } = [];
  public string SummaryLabel { get; init; } = "";

  internal global::Dokime.GridChart ToMessage()
  {
    var grid = new global::Dokime.GridChart { Row = Row.Message.Clone(), Column = Column.Message.Clone(), Frame = Frame.Message.Clone(), SummaryLabel = SummaryLabel };
    grid.Rows.Add(Rows.Select(entry => entry.ToMessage()));
    grid.Columns.Add(Columns.Select(entry => entry.ToMessage()));
    grid.Highlights.Add(Highlights.Select(highlight => highlight.ToMessage()));
    return grid;
  }
}

/// <summary>A Plot of One Kind: It Owns X, Axes, Scales and Window; Each Trace Owns One Plotted Value.</summary>
/// <remarks>Left Without a Label, Its First Labelled Trace Names It.</remarks>
public abstract record Plot(string? Label) : Card
{
  private protected abstract PlotKind Kind
  {
    get;
  }
  public string? Identifier
  {
    get; init;
  }
  /// <summary>One Sentence on What the Plot Shows, Under Its Title.</summary>
  public string Description { get; init; } = "";
  /// <summary>The Plotted Values, One Trace Each; an Expression Converts Into a Left-Axis Trace.</summary>
  public IReadOnlyList<Trace> Y { get; init; } = [];
  public string Unit { get; init; } = "";
  public IReadOnlyList<Filter> Filters { get; init; } = [];

  /// <summary>Writes This Kind's Own Options.</summary>
  private protected abstract void Options(global::Dokime.Plot plot);

  private protected override global::Dokime.Card Body()
  {
    var plot = new global::Dokime.Plot { Kind = Kind, Unit = Unit };
    plot.Traces.Add(Y.Select(trace => trace.ToMessage()));
    plot.Filters.Add(Filters.Select(filter => filter.Message.Clone()));
    Options(plot);
    // The Declared Field Label Titles the Plot; Its Traces Stay Unlabelled, So the Host Labels Them.
    var declared = Y.Select(trace => (trace.Z ?? trace.Y)?.Title).FirstOrDefault(title => !string.IsNullOrEmpty(title));
    var named = plot.Traces.FirstOrDefault() is { } first ? first.Z ?? first.Y : plot.X;
    plot.Metadata = Labels.Metadata(Label ?? declared ?? (named is null ? "Plot" : Labels.Of(named)), Identifier);
    plot.Metadata.Description = Description;
    return new()
    {
      Metadata = plot.Metadata.Clone(),
      Plot = plot
    };
  }
}

public sealed record TimeSeries(string? Label = null) : Plot(Label)
{
  private protected override PlotKind Kind => PlotKind.TimeSeries;
  public Expression? SeriesBy
  {
    get; init;
  }
  public PlotStyle Style
  {
    get; init;
  }
  public AxisScale YScale
  {
    get; init;
  }
  public uint? DisplayPoints
  {
    get; init;
  }
  public IReadOnlyList<ReferenceLine> ReferenceLines { get; init; } = [];
  public IReadOnlyList<ReferenceBand> ReferenceBands { get; init; } = [];
  public IReadOnlyList<Templates.RecordName> Markers { get; init; } = [];

  private protected override void Options(global::Dokime.Plot plot)
  {
    plot.SeriesBy = SeriesBy?.Message.Clone();
    plot.Style = Style;
    plot.YScale = YScale;
    if (DisplayPoints is { } points)
      plot.DisplayPoints = points;
    plot.ReferenceLines.Add(ReferenceLines.Select(line => line.ToMessage()));
    plot.ReferenceBands.Add(ReferenceBands.Select(band => band.ToMessage()));
    plot.MarkerRecords.Add(Markers.Select(record => record.Identifier));
  }
}
public sealed record FrequencySeries(string? Label = null) : Plot(Label)
{
  private protected override PlotKind Kind => PlotKind.FrequencySeries;
  public PlotStyle Style
  {
    get; init;
  }
  public AxisScale XScale
  {
    get; init;
  }
  public AxisScale YScale
  {
    get; init;
  }
  public double? SampleRateHz
  {
    get; init;
  }
  public uint? InputSamples
  {
    get; init;
  }
  public IReadOnlyList<ReferenceLine> ReferenceLines { get; init; } = [];
  public IReadOnlyList<ReferenceBand> ReferenceBands { get; init; } = [];

  private protected override void Options(global::Dokime.Plot plot)
  {
    plot.Style = Style;
    plot.XScale = XScale;
    plot.YScale = YScale;
    if (SampleRateHz is { } rate)
      plot.SampleRateHz = rate;
    if (InputSamples is { } samples)
      plot.InputSamples = samples;
    plot.ReferenceLines.Add(ReferenceLines.Select(line => line.ToMessage()));
    plot.ReferenceBands.Add(ReferenceBands.Select(band => band.ToMessage()));
  }
}
public sealed record Xy(string? Label = null) : Plot(Label)
{
  private protected override PlotKind Kind => PlotKind.Xy;
  public Expression? X
  {
    get; init;
  }
  public Expression? SeriesBy
  {
    get; init;
  }
  public PlotStyle Style
  {
    get; init;
  }
  public AxisScale XScale
  {
    get; init;
  }
  public AxisScale YScale
  {
    get; init;
  }
  public XyInterval? Interval
  {
    get; init;
  }
  public uint? DisplayPoints
  {
    get; init;
  }
  public IReadOnlyList<ReferenceLine> ReferenceLines { get; init; } = [];
  public IReadOnlyList<ReferenceBand> ReferenceBands { get; init; } = [];

  private protected override void Options(global::Dokime.Plot plot)
  {
    plot.X = X?.Message.Clone();
    plot.SeriesBy = SeriesBy?.Message.Clone();
    plot.Style = Style;
    plot.XScale = XScale;
    plot.YScale = YScale;
    if (Interval is { } interval)
      plot.Interval = interval;
    if (DisplayPoints is { } points)
      plot.DisplayPoints = points;
    plot.ReferenceLines.Add(ReferenceLines.Select(line => line.ToMessage()));
    plot.ReferenceBands.Add(ReferenceBands.Select(band => band.ToMessage()));
  }
}
public sealed record Trajectory(string? Label = null) : Plot(Label)
{
  private protected override PlotKind Kind => PlotKind.Trajectory;
  public Expression? X
  {
    get; init;
  }
  public Expression? SeriesBy
  {
    get; init;
  }
  public PlotStyle Style
  {
    get; init;
  }
  public AxisScale XScale
  {
    get; init;
  }
  public AxisScale YScale
  {
    get; init;
  }
  public uint? DisplayPoints
  {
    get; init;
  }
  public IReadOnlyList<ReferenceLine> ReferenceLines { get; init; } = [];
  public IReadOnlyList<ReferenceBand> ReferenceBands { get; init; } = [];

  private protected override void Options(global::Dokime.Plot plot)
  {
    plot.X = X?.Message.Clone();
    plot.SeriesBy = SeriesBy?.Message.Clone();
    plot.Style = Style;
    plot.XScale = XScale;
    plot.YScale = YScale;
    if (DisplayPoints is { } points)
      plot.DisplayPoints = points;
    plot.ReferenceLines.Add(ReferenceLines.Select(line => line.ToMessage()));
    plot.ReferenceBands.Add(ReferenceBands.Select(band => band.ToMessage()));
  }
}
/// <summary>A Contour Reads Each Trace's Z Over the Plot's X and the Trace's Y.</summary>
public sealed record Contour(string? Label = null) : Plot(Label)
{
  private protected override PlotKind Kind => PlotKind.Contour;
  public Expression? X
  {
    get; init;
  }
  public Reduction? Reduction
  {
    get; init;
  }
  public ContourRender Render
  {
    get; init;
  }
  public IReadOnlyList<ReferenceLine> ReferenceLines { get; init; } = [];
  public IReadOnlyList<ReferenceBand> ReferenceBands { get; init; } = [];

  private protected override void Options(global::Dokime.Plot plot)
  {
    plot.X = X?.Message.Clone();
    if (Reduction is { } reduction)
      plot.Reduction = reduction;
    plot.Render = Render;
    plot.ReferenceLines.Add(ReferenceLines.Select(line => line.ToMessage()));
    plot.ReferenceBands.Add(ReferenceBands.Select(band => band.ToMessage()));
  }
}
/// <summary>A Heat Strip Shows Each Cell's Last Value Unless Another Reduction Is Chosen.</summary>
public sealed record HeatStrip(string? Label = null) : Plot(Label)
{
  private protected override PlotKind Kind => PlotKind.HeatStrip;
  public Expression? Cells
  {
    get; init;
  }
  public Expression? Facet
  {
    get; init;
  }
  public Reduction? Reduction { get; init; } = global::Dokime.Reduction.Last;

  private protected override void Options(global::Dokime.Plot plot)
  {
    plot.Cell = Cells?.Message.Clone();
    plot.Facet = Facet?.Message.Clone();
    if (Reduction is { } reduction)
      plot.Reduction = reduction;
  }
}
public sealed record GridChart(string? Label = null) : Plot(Label)
{
  private protected override PlotKind Kind => PlotKind.GridChart;
  public Grid? Grid
  {
    get; init;
  }
  public Reduction? Reduction
  {
    get; init;
  }

  private protected override void Options(global::Dokime.Plot plot)
  {
    plot.Grid = Grid?.ToMessage();
    if (Reduction is { } reduction)
      plot.Reduction = reduction;
  }
}
/// <summary>A Bar per Category of X; Y Aggregates Choose Each Bar's Height.</summary>
public sealed record Bar(string? Label = null) : Plot(Label)
{
  private protected override PlotKind Kind => PlotKind.Bar;
  public Expression? X
  {
    get; init;
  }
  public Expression? SeriesBy
  {
    get; init;
  }
  public BarArrangement? Arrangement
  {
    get; init;
  }
  public bool Pareto
  {
    get; init;
  }

  private protected override void Options(global::Dokime.Plot plot)
  {
    plot.X = X?.Message.Clone();
    plot.SeriesBy = SeriesBy?.Message.Clone();
    if (Arrangement is { } arrangement)
      plot.Arrangement = arrangement;
    plot.Pareto = Pareto;
  }
}
/// <summary>A Slice per Category of X.</summary>
public sealed record Pie(string? Label = null) : Plot(Label)
{
  private protected override PlotKind Kind => PlotKind.Pie;
  public Expression? X
  {
    get; init;
  }
  public double? Hole
  {
    get; init;
  }

  private protected override void Options(global::Dokime.Plot plot)
  {
    plot.X = X?.Message.Clone();
    if (Hole is { } hole)
      plot.Hole = hole;
  }
}
/// <summary>A Histogram Bins Each Trace's Y.</summary>
public sealed record Histogram(string? Label = null) : Plot(Label)
{
  private protected override PlotKind Kind => PlotKind.Histogram;
  public Expression? SeriesBy
  {
    get; init;
  }
  public uint? Bins
  {
    get; init;
  }

  private protected override void Options(global::Dokime.Plot plot)
  {
    plot.SeriesBy = SeriesBy?.Message.Clone();
    if (Bins is { } bins)
      plot.HistogramBins = bins;
  }
}
public sealed record BoxPlot(string? Label = null) : Plot(Label)
{
  private protected override PlotKind Kind => PlotKind.BoxPlot;
  public Expression? SeriesBy
  {
    get; init;
  }

  private protected override void Options(global::Dokime.Plot plot)
  {
    plot.SeriesBy = SeriesBy?.Message.Clone();
  }
}

public sealed record Tile(string Label, Expression Value)
{
  public string Unit { get; init; } = "";
}

/// <summary>A Card of Headline Values.</summary>
public sealed record Summary(string Label = "Summary") : Card
{
  public IReadOnlyList<Tile> Tiles { get; init; } = [];

  private protected override global::Dokime.Card Body()
  {
    var summary = new global::Dokime.Summary();
    summary.Tiles.Add(Tiles.Select(tile => new SummaryTile { Metadata = Labels.Metadata(tile.Label), Value = tile.Value.Message.Clone(), Unit = tile.Unit }));
    return new()
    {
      Metadata = Labels.Metadata(Label),
      Summary = summary
    };
  }
}

/// <summary>A Markdown Card.</summary>
public sealed record Text(string Label, string Markdown) : Card
{
  private protected override global::Dokime.Card Body() => new() { Metadata = Labels.Metadata(Label), Markdown = Markdown };
}

/// <summary>The Execution's Records.</summary>
public sealed record Records(string Label = "Records") : Card
{
  public string? Identifier
  {
    get; init;
  }

  private protected override global::Dokime.Card Body() => new() { Metadata = Labels.Metadata(Label, Identifier), Evidence = EvidenceCard.Records };
}

/// <summary>The Execution's Traceability Evidence.</summary>
public sealed record Traceability(string Label = "Traceability") : Card
{
  private protected override global::Dokime.Card Body() => new() { Metadata = Labels.Metadata(Label), Evidence = EvidenceCard.Traceability };
}

/// <summary>
/// A Borderless Grid: Its Cards Fill Columns of Relative Widths Left to Right, Then Wrap Onto the Next Row.
/// No Widths Stacks the Cards in One Column; Widths = [1, 1] Sets Two Cards Side by Side.
/// </summary>
public sealed record Layout : Card
{
  /// <summary>Relative Column Widths; [2, 1] Gives the First Column Two Thirds of the Width.</summary>
  public IReadOnlyList<uint> Widths { get; init; } = [];
  public IReadOnlyList<Card> Cards { get; init; } = [];

  private protected override global::Dokime.Card Body()
  {
    var layout = new global::Dokime.Layout();
    layout.Widths.Add(Widths);
    layout.Cards.Add(Cards.Select(card => card.ToMessage()));
    return new()
    {
      Arrangement = layout
    };
  }
}

/// <summary>Repeats a Section Once per Distinct Value, Labelled From the Template.</summary>
public sealed record Repeat(Expression Value)
{
  public string LabelTemplate { get; init; } = "";
  public Expression? OrderBy
  {
    get; init;
  }
}

/// <summary>A Titled Group of Cards and Nested Sections.</summary>
public sealed record Section(string Label)
{
  public string? Identifier
  {
    get; init;
  }
  public IReadOnlyList<Card> Cards { get; init; } = [];
  public IReadOnlyList<Section> Sections { get; init; } = [];
  public Repeat? Repeat
  {
    get; init;
  }
  /// <summary>Starts the Section Closed; Readers Can Still Open and Close Every Section.</summary>
  public bool Collapsed
  {
    get; init;
  }

  internal global::Dokime.Section ToMessage()
  {
    var section = new global::Dokime.Section { Metadata = Labels.Metadata(Label, Identifier), Collapsed = Collapsed };
    section.Cards.Add(Cards.Select(card => card.ToMessage()));
    section.Sections.Add(Sections.Select(child => child.ToMessage()));
    if (Repeat is { } repeat)
      section.Repeat = new SectionRepeat { Value = repeat.Value.Message.Clone(), LabelTemplate = repeat.LabelTemplate, OrderBy = repeat.OrderBy?.Message.Clone() };
    return section;
  }
}

public sealed record Document(string Label)
{
  public string? Identifier
  {
    get; init;
  }
  public IReadOnlyList<Section> Sections { get; init; } = [];

  internal global::Dokime.Document ToMessage()
  {
    var document = new global::Dokime.Document { Metadata = Labels.Metadata(Label, Identifier) };
    document.Sections.Add(Sections.Select(section => section.ToMessage()));
    WarnDuplicateCards(document.Sections);
    return document;
  }

  private static void WarnDuplicateCards(IEnumerable<global::Dokime.Section> sections)
  {
    var claimed = new Dictionary<string, string>();
    var pending = new Stack<global::Dokime.Section>(sections.Reverse());
    while (pending.TryPop(out var section))
    {
      foreach (var card in Leaves(section.Cards).Where(card => card.Metadata is { Identifier.Length: > 0 }))
      {
        var identity = card.Metadata.Identifier;
        if (!claimed.TryAdd(identity, section.Metadata?.Label ?? ""))
        {
          var title = card.Metadata.Label.Length > 0 ? card.Metadata.Label : identity;
          Console.Error.WriteLine(
            $"Give Card \"{title}\" in Section \"{section.Metadata?.Label}\" a Distinct Label or Identifier: a Card in Section \"{claimed[identity]}\" Already Uses \"{identity}\"");
        }
      }
      foreach (var child in section.Sections.Reverse())
        pending.Push(child);
    }
  }

  /// <summary>The Cards Looking Through Layouts, Depth First.</summary>
  private static IEnumerable<global::Dokime.Card> Leaves(IEnumerable<global::Dokime.Card> cards) =>
    cards.SelectMany(card => card.BodyCase == global::Dokime.Card.BodyOneofCase.Arrangement ? Leaves(card.Arrangement.Cards) : new[] { card });
}

internal static partial class Labels
{
  public static Metadata Metadata(string label, string? identifier = null) => new()
  {
    Identifier = string.IsNullOrEmpty(identifier) ? string.Join('.', Words().Split(label).Where(word => word.Length > 0).Select(word => word.ToLowerInvariant())) : identifier,
    Label = label,
  };

  public static string Of(DataExpression value) => value switch
  {
    { Label.Length: > 0 } => value.Label,
    { KindCase: DataExpression.KindOneofCase.Stream } => value.Stream.Field,
    { KindCase: DataExpression.KindOneofCase.Record } => value.Record.Field,
    { KindCase: DataExpression.KindOneofCase.Transform } => Of(value.Transform.Input),
    { KindCase: DataExpression.KindOneofCase.Aggregate } => Of(value.Aggregate.Input),
    _ => "Value",
  };

  [GeneratedRegex(@"[^\p{L}\p{N}]+")]
  private static partial Regex Words();
}
