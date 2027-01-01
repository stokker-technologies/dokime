/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using Dokime.Templates;
using Dokime;
using Dokime.Documents;
using Google.Protobuf;

var input = Expression.Field("scan", "temperature");
var sampled = input.At("status");
var bounded = input.At("status", TimeSpan.FromSeconds(0.5));
var sampledRoundtrip = DataExpression.Parser.ParseFrom(bounded.Message.ToByteArray());
if (sampled.Message.Transform.At.HasWithinS || sampledRoundtrip.Transform.At.WithinS != 0.5 ||
    sampledRoundtrip.Transform.At.RecordType != "status" || !sampled.Detail("event").Message.Transform.Input.Equals(sampled.Message))
  throw new InvalidOperationException("Telemetry at Record: Preserve the Record and Optional Tolerance");
var band = new Dokime.Documents.ReferenceBand { Center = ScanParameters.Field(row => row.Target), Tolerance = ScanParameters.Field(row => row.Tolerance) };
var surface = new Contour("Temperature Map")
{
  Identifier = "temperature.map",
  X = Expression.Field("scan", "position_x"),
  Y = [new Dokime.Documents.Trace(Expression.Field("scan", "position_y")) { Z = input * 2 - 1 }],
  Reduction = Reduction.Mean,
  Render = ContourRender.Bands,
  ReferenceBands = [band],
};
var section = new Dokime.Documents.Section("Map") { Cards = [surface] };
var document = new Dokime.Documents.Document("Scan") { Sections = [section] }.ToMessage();
var decoded = Dokime.Document.Parser.ParseFrom(document.ToByteArray());
if (decoded.Metadata.Identifier != "scan" || decoded.Sections[0].Metadata.Identifier != "map" ||
    decoded.Sections[0].Cards[0].Plot.Metadata.Identifier != "temperature.map" ||
    decoded.Sections[0].Cards[0].Plot.Traces.Count != 1 ||
    decoded.Sections[0].Cards[0].Plot.Traces[0].Y.Stream.Field != "position_y" ||
    decoded.Sections[0].Cards[0].Plot.Traces[0].Z.Arithmetic.Left.Arithmetic.Left.Stream.Field != "temperature" ||
    decoded.Sections[0].Cards[0].Plot.Traces[0].Z.Arithmetic.Operator != ArithmeticOperator.Subtract ||
    (input - input.Median()).Message.Arithmetic.Right.Aggregate.Kind != Aggregate.Median ||
    decoded.Sections[0].Cards[0].Plot.Render != ContourRender.Bands ||
    decoded.Sections[0].Cards[0].Plot.ReferenceBands[0].Center.Parameter != "goal" ||
    decoded.Sections[0].Cards[0].Plot.ReferenceBands[0].Tolerance.Parameter != "tolerance")
  throw new InvalidOperationException("canonical contour operands were not copied");

var playback = new Grid(Expression.Field("scan", "row"), Expression.Field("scan", "column"), Expression.Field("scan", "timestamp"))
{
  Rows = [new Dokime.Documents.GridAxisEntry("sensor", "Sensor")],
  Columns = [new Dokime.Documents.GridAxisEntry("site", "Site")],
};
var grid = new Dokime.Documents.GridChart { Y = [Expression.Field("scan", "value")], Grid = playback, Reduction = Reduction.Max }.ToMessage().Plot;
if (grid.Grid.Frame.Stream.Field != "timestamp" || grid.Reduction != Reduction.Max || grid.Metadata.Label != "value")
  throw new InvalidOperationException("canonical grid bindings differ");
var line = new TimeSeries("Voltage") { Identifier = "voltage", Unit = "V", Columns = 6, Y = [Expression.Field("samples", "voltage")] };
var cards = new Dokime.Documents.Section("Values") { Cards = [line, new Records { Identifier = "records" }] }.ToMessage().Cards;
if (cards[0].Plot.Traces.Count != 1 || cards[0].Layout.Columns != 6 || cards[0].Metadata.Identifier != "voltage" ||
    cards[1].Evidence != EvidenceCard.Records || cards[1].Metadata.Identifier != "records")
  throw new InvalidOperationException("Cards: Preserve Their Owned Plot, Layout and Evidence Kind");
var trio = new Dokime.Documents.Layout { Widths = [1, 1, 1], Cards = [new Records { Identifier = "notes" }, new Text("Log", "Quiet."), new Traceability()] };
var supply = new Dokime.Documents.Layout { Widths = [2, 1], Columns = 8, Cards = [line with { Rows = 2 }, new Dokime.Documents.Summary(), trio] };
var arranged = Dokime.Card.Parser.ParseFrom(supply.ToMessage().ToByteArray());
if (!arranged.Arrangement.Widths.SequenceEqual([2u, 1u]) || arranged.Layout.Columns != 8 || arranged.Arrangement.Cards[0].Layout.Rows != 2 ||
    arranged.Arrangement.Cards[1].Layout is not null || arranged.Arrangement.Cards[2].Arrangement.Cards.Count != 3)
  throw new InvalidOperationException("Layouts: Preserve Widths, Spans and Nested Layouts");
var point = new Dokime.Documents.Section("Point") { Cards = [new Dokime.Documents.Summary()] };
var duplicated = new Dokime.Documents.Document("Report") { Sections = [new("Setup") { Cards = [new Dokime.Documents.Summary()] }, new("Results") { Sections = [point] }] };
var standardError = Console.Error;
var warnings = new StringWriter();
Console.SetError(warnings);
duplicated.ToMessage();
Console.SetError(standardError);
if (!warnings.ToString().Contains("\"Summary\" in Section \"Point\"") || !warnings.ToString().Contains("Section \"Setup\""))
  throw new InvalidOperationException("Documents: Warn About Cards Sharing an Identity");

var cells = new HeatStrip { Y = [Expression.Field("scan", "value")], Cells = Expression.Field("scan", "cell"), Facet = Expression.Field("scan", "facet") };
if (cells.ToMessage().Plot.Reduction != Reduction.Last)
  throw new InvalidOperationException("Heat Strip: Preserve the Default Reducer");
foreach (var reduction in new[] { Reduction.Last, Reduction.Max, Reduction.Mean, Reduction.Count })
{
  var roundtrip = Dokime.Plot.Parser.ParseFrom((cells with
  {
    Reduction = reduction
  }).ToMessage().Plot.ToByteArray());
  if (roundtrip.Kind != PlotKind.HeatStrip || roundtrip.Cell.Stream.Field != "cell" ||
      roundtrip.Facet.Stream.Field != "facet" || roundtrip.Reduction != reduction || roundtrip.Traces.Count != 1)
    throw new InvalidOperationException("Heat Strip: Preserve the Serialized Bindings and Reducer");
}

Console.WriteLine("6 builder tests passed");

internal sealed class ScanParameters : Parameters
{
  [Parameter("Target", Identifier = "goal")]
  public double Target { get; init; } = 20.0;
  [Parameter("Tolerance")]
  public double Tolerance { get; init; } = 0.5;
}
