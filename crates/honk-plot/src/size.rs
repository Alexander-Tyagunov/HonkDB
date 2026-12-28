//! The memory of a plot, for a program that keeps many of them.

use crate::{Group, Kind, Shape};

impl Shape {
    /// The bytes that it holds, with the free places at the end of its lists and texts.
    pub fn size(&self) -> usize {
        let y = if let Kind::Scatter { y } = &self.kind { y.capacity() } else { 0 };
        let split = self.split_name.as_ref().map_or(0, String::capacity);
        let texts = [&self.title, &self.x_name, &self.value_name].map(String::capacity);
        let series = self.series.iter().map(|series| {
            let name = series.group.as_ref().map_or(0, |group| group.label.capacity());
            name + room(&series.values)
        });
        let labels = self.groups.iter().map(|group: &Group| group.label.capacity());
        let lists = room(&self.groups) + room(&self.series) + room(&self.points);
        let numbers = room(&self.without_x) + series.sum::<usize>();
        let names = y + split + texts.iter().sum::<usize>() + labels.sum::<usize>();
        size_of::<Self>() + lists + numbers + names
    }
}

fn room<T>(list: &Vec<T>) -> usize {
    list.capacity() * size_of::<T>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Amount;

    fn plot(groups: usize, series: usize, name: usize) -> usize {
        let names = |count: usize| (0..count).map(|i| format!("{i:0name$}"));
        let series = names(series).map(|own| (Some(own), vec![1.0; groups])).collect();
        Shape::of_numbers(Kind::Heatmap, "t", ("x", "n"), names(groups).collect(), series).size()
    }

    #[test]
    fn the_size_has_all_names_and_numbers() {
        let number = size_of::<Option<Amount>>();
        let least = 1_200 * size_of::<Group>() + (1_200 + 8) * 200 + 1_200 * 8 * number;
        let large = plot(1_200, 8, 200);
        assert!((least..2 * least).contains(&large), "{large} {least}");
        assert!(plot(1_200, 8, 100) + 1_200 * 100 <= large, "the names count");
        assert!(plot(1_200, 4, 200) + 1_200 * 4 * number <= large, "the numbers count");
    }
}
